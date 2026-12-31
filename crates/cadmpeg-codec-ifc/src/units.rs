// SPDX-License-Identifier: Apache-2.0
//! ISO 16739-1 `IFCUNITASSIGNMENT` resolution and canonical CADIR unit normalization.
//!
//! CADIR stores lengths in millimetres, plane angles in radians, mass in
//! kilograms, and time in seconds. When an IFC exchange omits or states an
//! unrecognized unit assignment, lengths default to metres (`1000.0 mm/m`) and
//! angles default to radians (`1.0 rad/rad`), and an explicit
//! [`IfcLossCode::UnitsUnrecognized`] loss is recorded.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::BTreeSet;

use cadmpeg_ir::design::units::{UnitSymbol, UnitSystem};
use cadmpeg_ir::part21::strings::DirectText;
use cadmpeg_ir::report::loss::LossNote;

use crate::loss::IfcLossCode;
use crate::parse::{EntityGraph, IfcValue};

// resource-cap: MAX_UNIT_DEPTH = 1
const MAX_UNIT_DEPTH: usize = 8;

/// Resolved unit conversion factors from IFC exchange units to canonical CADIR units.
#[derive(Debug, Clone)]
pub(crate) struct UnitFactors {
    pub(crate) length_to_mm: f64,
    pub(crate) angle_to_rad: f64,
    pub(crate) area_to_mm2: f64,
    pub(crate) volume_to_mm3: f64,
    pub(crate) mass_to_kg: f64,
    pub(crate) time_to_s: f64,
    pub(crate) length_symbol: UnitSymbol,
    pub(crate) angle_symbol: Option<UnitSymbol>,
    pub(crate) mass_symbol: Option<UnitSymbol>,
    pub(crate) time_symbol: Option<UnitSymbol>,
}

impl Default for UnitFactors {
    fn default() -> Self {
        // ISO 16739-1 SI base units when unit assignment is absent.
        Self {
            length_to_mm: cadmpeg_ir::scalar::Magnification::MILLIMETERS_PER_METER.get(),
            angle_to_rad: 1.0,
            area_to_mm2: cadmpeg_ir::physics::SQUARE_MM_PER_SQUARE_M,
            volume_to_mm3: cadmpeg_ir::physics::CUBIC_MM_PER_CUBIC_M,
            mass_to_kg: 1.0,
            time_to_s: 1.0,
            length_symbol: UnitSymbol::M,
            angle_symbol: Some(UnitSymbol::Rad),
            mass_symbol: None,
            time_symbol: None,
        }
    }
}

impl UnitFactors {
    pub(crate) fn to_unit_system(&self) -> UnitSystem {
        UnitSystem {
            angle: self.angle_symbol,
            mass: self.mass_symbol,
            time: self.time_symbol,
            ..UnitSystem::new(self.length_symbol)
        }
    }

    /// Returns a copy of `self` with the factor for `unit_id`'s unit type
    /// overridden when `unit_id` resolves to a recognized IFC unit entity.
    pub(crate) fn with_override(
        &self,
        graph: &EntityGraph,
        unit_id: Option<u64>,
        direct: DirectText,
    ) -> Self {
        let Some(id) = unit_id else {
            return self.clone();
        };
        let Some((unit_type, factor, symbol)) = resolve_single_unit(graph, id, direct) else {
            return self.clone();
        };
        let mut updated = self.clone();
        match unit_type.as_str() {
            "LENGTHUNIT" => {
                updated.length_to_mm = factor;
                if let Some(sym) = symbol {
                    updated.length_symbol = sym;
                }
            }
            "AREAUNIT" => updated.area_to_mm2 = factor,
            "VOLUMEUNIT" => updated.volume_to_mm3 = factor,
            "PLANEANGLEUNIT" => {
                updated.angle_to_rad = factor;
                updated.angle_symbol = symbol;
            }
            "MASSUNIT" => {
                updated.mass_to_kg = factor;
                updated.mass_symbol = symbol;
            }
            "TIMEUNIT" => {
                updated.time_to_s = factor;
                updated.time_symbol = symbol;
            }
            _ => {}
        }
        updated
    }
}

/// Resolves a single `IFCSIUNIT` or `IFCCONVERSIONBASEDUNIT` entity reference.
pub(crate) fn resolve_single_unit(
    graph: &EntityGraph,
    unit_id: u64,
    direct: DirectText,
) -> Option<(String, f64, Option<UnitSymbol>)> {
    let mut visiting = BTreeSet::new();
    let mut scratch = Vec::new();
    resolve_unit_entity(graph, unit_id, direct, 0, &mut visiting, &mut scratch)
}

/// Resolves the `IFCUNITASSIGNMENT` referenced by `project_id` (or falls back
/// to the first `IFCUNITASSIGNMENT` in `graph` if no project is present).
pub(crate) fn resolve_units(
    graph: &EntityGraph,
    project_id: Option<u64>,
    direct: DirectText,
    losses: &mut Vec<LossNote>,
) -> UnitFactors {
    let mut factors = UnitFactors::default();
    let assignment_id = project_id
        .and_then(|id| graph.get(id))
        .and_then(|rec| rec.ref_arg(8))
        .or_else(|| graph.ids_of_type("IFCUNITASSIGNMENT").first().copied());

    let Some(assignment_id) = assignment_id else {
        losses.push(IfcLossCode::UnitsUnrecognized.note(
            "IFCUNITASSIGNMENT missing; defaulting lengths to metres (1000 mm) and angles to radians",
        ));
        return factors;
    };

    let Some(assignment) = graph.get(assignment_id) else {
        losses.push(IfcLossCode::UnitsUnrecognized.note(format!(
            "IFCUNITASSIGNMENT #{assignment_id} not found; defaulting lengths to metres (1000 mm)"
        )));
        return factors;
    };

    let Some(unit_refs) = assignment.list_arg(0) else {
        losses.push(IfcLossCode::UnitsUnrecognized.note(format!(
            "IFCUNITASSIGNMENT #{assignment_id} has no unit list; defaulting lengths to metres (1000 mm)"
        )));
        return factors;
    };

    let mut saw_length = false;
    let mut scratch_losses = Vec::new();
    for item in unit_refs {
        let Some(unit_id) = item.as_ref_id() else {
            continue;
        };
        let mut visiting = BTreeSet::new();
        let Some((unit_type, factor, symbol)) = resolve_unit_entity(
            graph,
            unit_id,
            direct,
            0,
            &mut visiting,
            &mut scratch_losses,
        ) else {
            continue;
        };
        match unit_type.as_str() {
            "LENGTHUNIT" => {
                saw_length = true;
                factors.length_to_mm = factor;
                if let Some(sym) = symbol {
                    factors.length_symbol = sym;
                }
            }
            "AREAUNIT" => {
                factors.area_to_mm2 = factor;
            }
            "VOLUMEUNIT" => {
                factors.volume_to_mm3 = factor;
            }
            "PLANEANGLEUNIT" => {
                factors.angle_to_rad = factor;
                factors.angle_symbol = symbol;
            }
            "MASSUNIT" => {
                factors.mass_to_kg = factor;
                factors.mass_symbol = symbol;
            }
            "TIMEUNIT" => {
                factors.time_to_s = factor;
                factors.time_symbol = symbol;
            }
            _ => {}
        }
    }

    if saw_length {
        // Also check whether any explicit PLANEANGLEUNIT failed to resolve.
        for item in unit_refs {
            let Some(unit_id) = item.as_ref_id() else {
                continue;
            };
            let Some(rec) = graph.get(unit_id) else {
                continue;
            };
            if rec.enum_arg(1) == Some("PLANEANGLEUNIT") {
                let mut visiting = BTreeSet::new();
                if resolve_unit_entity(
                    graph,
                    unit_id,
                    direct,
                    0,
                    &mut visiting,
                    &mut scratch_losses,
                )
                .is_none()
                {
                    losses.push(IfcLossCode::UnitsUnrecognized.note(format!(
                        "PLANEANGLEUNIT #{unit_id} unrecognized; defaulting angles to radians"
                    )));
                }
            }
        }
    } else {
        losses.push(IfcLossCode::UnitsUnrecognized.note(format!(
            "IFCUNITASSIGNMENT #{assignment_id} lacks a recognized LENGTHUNIT; defaulting lengths to metres (1000 mm)"
        )));
    }

    factors
}

fn resolve_unit_entity(
    graph: &EntityGraph,
    unit_id: u64,
    direct: DirectText,
    depth: usize,
    visiting: &mut BTreeSet<u64>,
    losses: &mut Vec<LossNote>,
) -> Option<(String, f64, Option<UnitSymbol>)> {
    if depth >= MAX_UNIT_DEPTH || !visiting.insert(unit_id) {
        return None;
    }
    let rec = graph.get(unit_id)?;
    let result = match rec.type_name.as_str() {
        "IFCSIUNIT" => resolve_si_unit(rec),
        "IFCCONVERSIONBASEDUNIT" => {
            resolve_conversion_unit(graph, rec, direct, depth, visiting, losses)
        }
        _ => None,
    };
    visiting.remove(&unit_id);
    result
}

fn resolve_si_unit(rec: &crate::parse::EntityRecord) -> Option<(String, f64, Option<UnitSymbol>)> {
    let unit_type = rec.enum_arg(1)?;
    let prefix = rec.enum_arg(2);
    let name = rec.enum_arg(3)?;
    let scale = si_prefix_scale(prefix)?;
    match (unit_type, name) {
        ("LENGTHUNIT", "METRE") => {
            let to_mm = scale * cadmpeg_ir::scalar::Magnification::MILLIMETERS_PER_METER.get();
            if !to_mm.is_finite() || to_mm <= 0.0 {
                return None;
            }
            let sym = match prefix {
                Some("NANO") => Some(UnitSymbol::Nm),
                Some("MICRO") => Some(UnitSymbol::Um),
                Some("MILLI") => Some(UnitSymbol::Mm),
                Some("CENTI") => Some(UnitSymbol::Cm),
                None => Some(UnitSymbol::M),
                Some("KILO") => Some(UnitSymbol::Km),
                _ => None,
            };
            Some(("LENGTHUNIT".to_owned(), to_mm, sym))
        }
        ("AREAUNIT", "SQUARE_METRE") => {
            let to_mm2 = (scale * cadmpeg_ir::scalar::Magnification::MILLIMETERS_PER_METER.get())
                * (scale * cadmpeg_ir::scalar::Magnification::MILLIMETERS_PER_METER.get());
            (to_mm2.is_finite() && to_mm2 > 0.0).then(|| ("AREAUNIT".to_owned(), to_mm2, None))
        }
        ("VOLUMEUNIT", "CUBIC_METRE") => {
            let edge_mm = scale * cadmpeg_ir::scalar::Magnification::MILLIMETERS_PER_METER.get();
            let to_mm3 = edge_mm * edge_mm * edge_mm;
            (to_mm3.is_finite() && to_mm3 > 0.0).then(|| ("VOLUMEUNIT".to_owned(), to_mm3, None))
        }
        ("PLANEANGLEUNIT", "RADIAN") => {
            Some(("PLANEANGLEUNIT".to_owned(), scale, Some(UnitSymbol::Rad)))
        }
        ("MASSUNIT", "GRAM") => {
            let to_kg = scale * 0.001;
            let sym = match prefix {
                None => Some(UnitSymbol::G),
                Some("KILO") => Some(UnitSymbol::Kg),
                _ => None,
            };
            (to_kg.is_finite() && to_kg > 0.0).then(|| ("MASSUNIT".to_owned(), to_kg, sym))
        }
        ("TIMEUNIT", "SECOND") => Some(("TIMEUNIT".to_owned(), scale, Some(UnitSymbol::S))),
        _ => None,
    }
}

fn resolve_conversion_unit(
    graph: &EntityGraph,
    rec: &crate::parse::EntityRecord,
    direct: DirectText,
    depth: usize,
    visiting: &mut BTreeSet<u64>,
    losses: &mut Vec<LossNote>,
) -> Option<(String, f64, Option<UnitSymbol>)> {
    let unit_type = rec.enum_arg(1)?;
    let name = rec
        .string_arg(2, direct, losses)
        .unwrap_or_default()
        .to_ascii_uppercase();

    // Prefer explicit IFCMEASUREWITHUNIT conversion factor when present.
    if let Some(mwu_id) = rec.ref_arg(3) {
        if let Some(mwu) = graph.get(mwu_id) {
            if mwu.type_name == "IFCMEASUREWITHUNIT" {
                let value = mwu.arg(0).and_then(IfcValue::as_number);
                let base_unit_id = mwu.ref_arg(1);
                if let (Some(value), Some(base_id)) = (value, base_unit_id) {
                    if let Some(next_depth) = depth.checked_add(1) {
                        if let Some((_, base_factor, _)) = resolve_unit_entity(
                            graph, base_id, direct, next_depth, visiting, losses,
                        ) {
                            let factor = value * base_factor;
                            if factor.is_finite() && factor > 0.0 {
                                let sym = conversion_unit_symbol(unit_type, &name);
                                return Some((unit_type.to_owned(), factor, sym));
                            }
                        }
                    }
                }
            }
        }
    }

    // Fallback to standard named imperial/angular conversion units.
    let inch_mm = UnitSymbol::In.canonical().0;
    let foot_mm = UnitSymbol::Ft.canonical().0;
    match (unit_type, name.as_str()) {
        ("LENGTHUNIT", "INCH") => Some(("LENGTHUNIT".to_owned(), inch_mm, Some(UnitSymbol::In))),
        ("LENGTHUNIT", "FOOT" | "FEET") => {
            Some(("LENGTHUNIT".to_owned(), foot_mm, Some(UnitSymbol::Ft)))
        }
        ("LENGTHUNIT", "YARD") => Some((
            "LENGTHUNIT".to_owned(),
            UnitSymbol::Yd.canonical().0,
            Some(UnitSymbol::Yd),
        )),
        ("LENGTHUNIT", "MILE") => Some((
            "LENGTHUNIT".to_owned(),
            UnitSymbol::Mi.canonical().0,
            Some(UnitSymbol::Mi),
        )),
        ("AREAUNIT", "SQUARE INCH" | "SQUARE_INCH") => {
            Some(("AREAUNIT".to_owned(), inch_mm * inch_mm, None))
        }
        ("AREAUNIT", "SQUARE FOOT" | "SQUARE_FOOT") => {
            Some(("AREAUNIT".to_owned(), foot_mm * foot_mm, None))
        }
        ("VOLUMEUNIT", "CUBIC INCH" | "CUBIC_INCH") => {
            Some(("VOLUMEUNIT".to_owned(), inch_mm * inch_mm * inch_mm, None))
        }
        ("VOLUMEUNIT", "CUBIC FOOT" | "CUBIC_FOOT") => {
            Some(("VOLUMEUNIT".to_owned(), foot_mm * foot_mm * foot_mm, None))
        }
        ("PLANEANGLEUNIT", "DEGREE") => Some((
            "PLANEANGLEUNIT".to_owned(),
            UnitSymbol::Deg.canonical().0,
            Some(UnitSymbol::Deg),
        )),
        ("PLANEANGLEUNIT", "GRAD" | "GRADIAN") => Some((
            "PLANEANGLEUNIT".to_owned(),
            UnitSymbol::Grad.canonical().0,
            Some(UnitSymbol::Grad),
        )),
        ("MASSUNIT", "POUND" | "LB") => Some((
            "MASSUNIT".to_owned(),
            UnitSymbol::Lb.canonical().0,
            Some(UnitSymbol::Lb),
        )),
        ("TIMEUNIT", "MINUTE") => Some(("TIMEUNIT".to_owned(), 60.0, None)),
        ("TIMEUNIT", "HOUR") => Some(("TIMEUNIT".to_owned(), 3_600.0, None)),
        ("TIMEUNIT", "DAY") => Some(("TIMEUNIT".to_owned(), 86_400.0, None)),
        _ => None,
    }
}

fn conversion_unit_symbol(unit_type: &str, upper_name: &str) -> Option<UnitSymbol> {
    match (unit_type, upper_name) {
        ("LENGTHUNIT", "INCH") => Some(UnitSymbol::In),
        ("LENGTHUNIT", "FOOT" | "FEET") => Some(UnitSymbol::Ft),
        ("LENGTHUNIT", "YARD") => Some(UnitSymbol::Yd),
        ("LENGTHUNIT", "MILE") => Some(UnitSymbol::Mi),
        ("PLANEANGLEUNIT", "DEGREE") => Some(UnitSymbol::Deg),
        ("PLANEANGLEUNIT", "GRAD" | "GRADIAN") => Some(UnitSymbol::Grad),
        ("MASSUNIT", "POUND" | "LB") => Some(UnitSymbol::Lb),
        _ => None,
    }
}

const SI_MICRO: f64 = 1e-6;
const SI_NANO: f64 = 1e-9;
const SI_PICO: f64 = 1e-12;
const SI_FEMTO: f64 = 1e-15;
const SI_ATTO: f64 = 1e-18;

fn si_prefix_scale(prefix: Option<&str>) -> Option<f64> {
    match prefix {
        None => Some(1.0),
        Some("EXA") => Some(1e18),
        Some("PETA") => Some(1e15),
        Some("TERA") => Some(1e12),
        Some("GIGA") => Some(1e9),
        Some("MEGA") => Some(1e6),
        Some("KILO") => Some(1e3),
        Some("HECTO") => Some(1e2),
        Some("DECA") => Some(1e1),
        Some("DECI") => Some(1e-1),
        Some("CENTI") => Some(1e-2),
        Some("MILLI") => Some(1e-3),
        Some("MICRO") => Some(SI_MICRO),
        Some("NANO") => Some(SI_NANO),
        Some("PICO") => Some(SI_PICO),
        Some("FEMTO") => Some(SI_FEMTO),
        Some("ATTO") => Some(SI_ATTO),
        _ => None,
    }
}
