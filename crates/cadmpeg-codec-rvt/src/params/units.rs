// SPDX-License-Identifier: Apache-2.0
//! Revit unit conversion helpers and `UnitsElem` parsing.
//!
//! Revit persists dimensioned internal values with feet in place of metres
//! (`1 ft = 0.3048 m`) and angles in radians. Parameter emission converts
//! lengths to millimetres, areas to square millimetres, volumes to cubic
//! millimetres, and preserves angles in radians; physical material data maps
//! to SI / CADIR canonical units (`kg/mm^3`, `Pa`, `W/(m*K)`, `J/(kg*K)`).

use std::collections::BTreeMap;

use cadmpeg_ir::design::units::{Quantity, UnitSymbol, UnitSystem};

use crate::model::{DisplayUnitEntry, ElementSummary, ProjectUnitsEntry, RvtModel};
use crate::reader::ObjectGraph;
use crate::value::FieldValue;

use crate::space::FEET_TO_MM;

pub(crate) const FOOT_TO_M: f64 = cadmpeg_ir::design::units::UnitSymbol::Ft.canonical().0
    / cadmpeg_ir::design::units::UnitSymbol::M.canonical().0;
pub(crate) const SQ_FT_TO_SQ_M: f64 = FOOT_TO_M * FOOT_TO_M;
pub(crate) const CU_FT_TO_CU_M: f64 = FOOT_TO_M * FOOT_TO_M * FOOT_TO_M;
const SQ_FT_TO_SQ_MM: f64 = FEET_TO_MM * FEET_TO_MM;
const CU_FT_TO_CU_MM: f64 = FEET_TO_MM * FEET_TO_MM * FEET_TO_MM;
const FT4_TO_MM4: f64 = SQ_FT_TO_SQ_MM * SQ_FT_TO_SQ_MM;
const FT6_TO_MM6: f64 = CU_FT_TO_CU_MM * CU_FT_TO_CU_MM;

/// Converts a Revit density (`kg/ft^3`) to `kg/m^3`.
pub(crate) fn density_kg_per_m3(internal: f64) -> f64 {
    internal / CU_FT_TO_CU_M
}

/// Converts a Revit stress or elastic modulus (`kg/(ft*s^2)`) to pascals (`Pa`).
pub(crate) fn pressure_pa(internal: f64) -> f64 {
    internal / FOOT_TO_M
}

/// Converts a Revit thermal conductivity (`kg*ft/(s^3*K)`) to `W/(m*K)`.
pub(crate) fn thermal_conductivity_w_per_mk(internal: f64) -> f64 {
    internal * FOOT_TO_M
}

/// Converts a Revit specific heat (`ft^2/(s^2*K)`) to `J/(kg*K)`.
pub(crate) fn specific_heat_j_per_kgk(internal: f64) -> f64 {
    internal * SQ_FT_TO_SQ_M
}

/// Converts an appearance-asset length into millimetres from either a
/// `ForgeTypeId` (Revit 2021+) or a pre-2021 integer unit code.
pub(crate) fn asset_length_to_mm(value: f64, unit: &str) -> Option<f64> {
    if !value.is_finite() {
        return None;
    }
    let tail = unit.rsplit(':').next().unwrap_or(unit);
    let base = tail.split('-').next().unwrap_or(tail);
    use cadmpeg_ir::design::units::UnitSymbol::{Cm, Ft, In, Mm, M};
    let factor = match base {
        "millimeters" | "2" => Mm.canonical().0,
        "centimeters" | "1" => Cm.canonical().0,
        "meters" => M.canonical().0,
        "feet" | "3" => Ft.canonical().0,
        "inches" | "6" => In.canonical().0,
        _ => return None,
    };
    let mm = value * factor;
    mm.is_finite().then_some(mm)
}

/// Strips a trailing `-X.Y.Z` version suffix from a `ForgeTypeId`.
pub(crate) fn unversioned_forge_id(id: &str) -> &str {
    match id.rsplit_once('-') {
        Some((stem, ver))
            if !ver.is_empty()
                && ver
                    .split('.')
                    .all(|seg| !seg.is_empty() && seg.bytes().all(|b| b.is_ascii_digit())) =>
        {
            stem
        }
        _ => id,
    }
}

/// Derives a CADIR [`UnitSystem`] from decoded project display units.
pub(crate) fn unit_system_from_project_units(units: &ProjectUnitsEntry) -> Option<UnitSystem> {
    let find_unit = |spec_stem: &str| -> Option<&str> {
        units
            .specs
            .iter()
            .find(|(k, _)| unversioned_forge_id(k) == spec_stem)
            .map(|(_, v)| v.unit.as_str())
    };
    if let Some(length_str) = find_unit("autodesk.spec.aec:length") {
        let length = map_unit_symbol(length_str)?;
        let angle = find_unit("autodesk.spec.aec:angle").and_then(map_unit_symbol);
        let mass = find_unit("autodesk.spec.aec.structural:mass").and_then(map_unit_symbol);
        let time = find_unit("autodesk.spec.aec:time").and_then(map_unit_symbol);
        return Some(UnitSystem {
            angle,
            mass,
            time,
            ..UnitSystem::new(length)
        });
    }
    let length = map_legacy_length_unit(units.legacy_length_display_unit?)?;
    Some(UnitSystem::new(length))
}

fn map_legacy_length_unit(display_unit: i64) -> Option<UnitSymbol> {
    Some(match display_unit {
        0 | 7 => UnitSymbol::M,
        1 => UnitSymbol::Cm,
        2 => UnitSymbol::Mm,
        3 | 4 => UnitSymbol::Ft,
        5 | 6 => UnitSymbol::In,
        _ => return None,
    })
}

fn map_unit_symbol(forge_unit: &str) -> Option<UnitSymbol> {
    let tail = forge_unit.rsplit(':').next().unwrap_or(forge_unit);
    let base = tail.split('-').next().unwrap_or(tail);
    Some(match base {
        "millimeters" => UnitSymbol::Mm,
        "centimeters" => UnitSymbol::Cm,
        "meters" | "metersCentimeters" => UnitSymbol::M,
        "feet" | "feetFractionalInches" | "usSurveyFeet" => UnitSymbol::Ft,
        "inches" | "fractionalInches" => UnitSymbol::In,
        "degrees" | "degreesMinutes" => UnitSymbol::Deg,
        "radians" => UnitSymbol::Rad,
        "gradians" => UnitSymbol::Grad,
        "kilograms" => UnitSymbol::Kg,
        "grams" => UnitSymbol::G,
        "poundsMass" => UnitSymbol::Lb,
        "seconds" => UnitSymbol::S,
        "milliseconds" => UnitSymbol::S,
        _ => return None,
    })
}

/// Returns the canonical CADIR [`Quantity`] exponents corresponding to a unit
/// label returned by [`convert_double`], or `None` for dimensionless values and
/// units involving base dimensions outside `(length, mass, angle, time)`.
pub(crate) fn unit_quantity(unit: &str) -> Option<Quantity> {
    Some(match unit {
        "mm" => Quantity::LENGTH,
        "mm2" => Quantity::AREA,
        "mm3" => Quantity::of(3, 0, 0, 0),
        "mm4" => Quantity::of(4, 0, 0, 0),
        "mm6" => Quantity::of(6, 0, 0, 0),
        "rad" => Quantity::ANGLE,
        "s" => Quantity::of(0, 0, 0, 1),
        "Hz" | "1/s" => Quantity::of(0, 0, 0, -1),
        "rad/s" => Quantity::of(0, 0, 1, -1),
        "mm/s" => Quantity::of(1, 0, 0, -1),
        "mm/s2" => Quantity::of(1, 0, 0, -2),
        "mm2/s" => Quantity::of(2, 0, 0, -1),
        "mm3/s" => Quantity::of(3, 0, 0, -1),
        "kg" => Quantity::of(0, 1, 0, 0),
        "kg/mm" => Quantity::of(-1, 1, 0, 0),
        "kg/mm2" => Quantity::of(-2, 1, 0, 0),
        "kg/mm3" => Quantity::of(-3, 1, 0, 0),
        "kg/s" => Quantity::of(0, 1, 0, -1),
        "mm3/kg" => Quantity::of(3, -1, 0, 0),
        "kg*mm/s2" => Quantity::of(1, 1, 0, -2),
        "kg/(mm*s2)" => Quantity::of(-1, 1, 0, -2),
        "kg/(mm2*s2)" => Quantity::of(-2, 1, 0, -2),
        "kg/s2" => Quantity::of(0, 1, 0, -2),
        "kg*mm2/s2" => Quantity::of(2, 1, 0, -2),
        "kg*mm2/s3" => Quantity::of(2, 1, 0, -3),
        "kg/s3" => Quantity::of(0, 1, 0, -3),
        "kg/(mm*s3)" => Quantity::of(-1, 1, 0, -3),
        "kg*mm/s3" => Quantity::of(1, 1, 0, -3),
        "kg/(mm*s)" => Quantity::of(-1, 1, 0, -1),
        "mm*s2/kg" => Quantity::of(1, -1, 0, 2),
        "mm2*s2/kg" => Quantity::of(2, -1, 0, 2),
        "s2/kg" => Quantity::of(0, -1, 0, 2),
        "s2/(kg*mm)" => Quantity::of(-1, -1, 0, 2),
        "s3/kg" => Quantity::of(0, -1, 0, 3),
        "kg*mm/(rad*s2)" => Quantity::of(1, 1, -1, -2),
        "kg*mm2/(rad*s2)" => Quantity::of(2, 1, -1, -2),
        _ => return None,
    })
}

/// Returns the converted value and unit label for a `Double` parameter given
/// its `spec_type_id` or built-in kind.
///
/// Revit persists dimensioned internal values in SI with feet (`0.3048 m` /
/// `304.8 mm`) in place of metres. Quantities expressible in CADIR's
/// `(mm, kg, rad, s)` basis convert to those canonical units; quantities with
/// other base dimensions (current, temperature, luminous intensity, currency)
/// convert to SI with metres and retain an explicit unit label. Unrecognized
/// `autodesk.spec.*` specs keep their raw value tagged `"revit_internal"`.
pub(crate) fn convert_double(
    raw: f64,
    spec_type_id: Option<&str>,
    fallback_unit: Option<&'static str>,
) -> (f64, &'static str) {
    if let Some(spec) = spec_type_id {
        let stem = unversioned_forge_id(spec);
        if let Some(rest) = stem.strip_prefix("autodesk.spec.") {
            if let Some((discipline, kind)) = rest.split_once(':') {
                if let Some(converted) = convert_aec_spec(raw, discipline, kind) {
                    return converted;
                }
            }
        }
        if let Some(rest) = stem.strip_prefix("autodesk.spec:") {
            if rest == "spec.number" {
                return (raw, "");
            }
        }
        if stem.starts_with("autodesk.spec.aec") || stem.starts_with("autodesk.spec.measurable:") {
            return (raw, "revit_internal");
        }
    }
    match fallback_unit {
        Some("mm") => (raw * FEET_TO_MM, "mm"),
        Some("rad") => (raw, "rad"),
        Some("mm2") => (raw * SQ_FT_TO_SQ_MM, "mm2"),
        Some("mm3") => (raw * CU_FT_TO_CU_MM, "mm3"),
        Some(other) => (raw, other),
        None => (raw, ""),
    }
}

fn convert_aec_spec(raw: f64, discipline: &str, kind: &str) -> Option<(f64, &'static str)> {
    let pair = match (discipline, kind) {
        // Length (ft -> mm)
        ("aec", "length" | "distance" | "sheetLength" | "decimalSheetLength")
        | (
            "aec.hvac",
            "ductSize" | "ductInsulationThickness" | "ductLiningThickness" | "roughness",
        )
        | ("aec.piping", "pipeSize" | "pipeDimension" | "pipeInsulationThickness" | "roughness")
        | ("aec.electrical", "cableTraySize" | "conduitSize" | "wireDiameter")
        | (
            "aec.structural",
            "barDiameter"
            | "crackWidth"
            | "displacement"
            | "reinforcementCover"
            | "reinforcementLength"
            | "reinforcementSpacing"
            | "reinforcementAreaPerUnitLength"
            | "sectionDimension"
            | "sectionProperty"
            | "surfaceAreaPerUnitLength",
        )
        | ("aec.infrastructure", "stationing" | "stationingInterval") => (raw * FEET_TO_MM, "mm"),

        // Area (ft^2 -> mm^2)
        ("aec", "area")
        | ("aec.hvac", "crossSection")
        | ("aec.structural", "sectionArea" | "reinforcementArea") => (raw * SQ_FT_TO_SQ_MM, "mm2"),

        // Volume and section modulus (ft^3 -> mm^3)
        ("aec" | "aec.piping", "volume")
        | ("aec.structural", "reinforcementVolume" | "sectionModulus") => {
            (raw * CU_FT_TO_CU_MM, "mm3")
        }

        // Higher section properties (ft^4 -> mm^4, ft^6 -> mm^6)
        ("aec.structural", "momentOfInertia") => (raw * FT4_TO_MM4, "mm4"),
        ("aec.structural", "warpingConstant") => (raw * FT6_TO_MM6, "mm6"),

        // Angle (rad)
        ("aec", "angle" | "rotationAngle" | "siteAngle") | ("aec.structural", "rotation") => {
            (raw, "rad")
        }

        // Time, frequency, angular speed
        ("aec", "time") | ("aec.structural", "period") => (raw, "s"),
        ("aec.electrical" | "aec.structural", "frequency") => (raw, "Hz"),
        ("aec.hvac", "airFlowDividedByVolume") => (raw, "1/s"),
        ("aec.hvac", "angularSpeed") | ("aec.structural", "pulsation") => (raw, "rad/s"),

        // Kinematics and volumetric flow (ft-based -> mm-based)
        ("aec", "speed")
        | ("aec.hvac", "velocity" | "airFlowDensity")
        | ("aec.piping" | "aec.structural", "velocity") => (raw * FEET_TO_MM, "mm/s"),
        ("aec.structural", "acceleration") => (raw * FEET_TO_MM, "mm/s2"),
        ("aec.hvac", "diffusivity") => (raw * SQ_FT_TO_SQ_MM, "mm2/s"),
        ("aec.hvac", "airFlow") | ("aec.piping", "flow") => (raw * CU_FT_TO_CU_MM, "mm3/s"),

        // Mass and mass distributions
        ("aec.piping" | "aec.structural", "mass") => (raw, "kg"),
        ("aec", "massDensity") | ("aec.hvac" | "aec.piping", "density") => {
            (raw / CU_FT_TO_CU_MM, "kg/mm3")
        }
        ("aec.piping", "pipeMassPerUnitLength") | ("aec.structural", "massPerUnitLength") => {
            (raw / FEET_TO_MM, "kg/mm")
        }
        ("aec.structural", "massPerUnitArea") => (raw / SQ_FT_TO_SQ_MM, "kg/mm2"),
        ("aec.hvac" | "aec.piping", "massPerTime") => (raw, "kg/s"),
        ("aec.energy", "isothermalMoistureCapacity") => (raw * CU_FT_TO_CU_MM, "mm3/kg"),

        // Mechanics: force, pressure/stress, friction, springs, moment, energy, power, viscosity
        ("aec.structural", "force" | "weight" | "linearMoment") => (raw * FEET_TO_MM, "kg*mm/s2"),
        ("aec.hvac" | "aec.piping", "pressure")
        | ("aec.structural", "stress" | "areaForce" | "lineSpringCoefficient")
        | ("aec.hvac", "powerPerFlow") => (raw / FEET_TO_MM, "kg/(mm*s2)"),
        ("aec.hvac" | "aec.piping", "friction")
        | ("aec.structural", "areaSpringCoefficient" | "unitWeight") => {
            (raw / SQ_FT_TO_SQ_MM, "kg/(mm2*s2)")
        }
        ("aec.structural", "linearForce" | "weightPerUnitLength" | "pointSpringCoefficient") => {
            (raw, "kg/s2")
        }
        ("aec.structural", "moment" | "energy") | ("aec.energy", "energy") => {
            (raw * SQ_FT_TO_SQ_MM, "kg*mm2/s2")
        }
        ("aec.electrical", "power" | "wattage")
        | ("aec.hvac", "power" | "coolingLoad" | "heatingLoad" | "heatGain") => {
            (raw * SQ_FT_TO_SQ_MM, "kg*mm2/s3")
        }
        ("aec.electrical", "powerDensity")
        | ("aec.hvac", "powerDensity" | "coolingLoadDividedByArea" | "heatingLoadDividedByArea") => {
            (raw, "kg/s3")
        }
        ("aec.hvac", "coolingLoadDividedByVolume" | "heatingLoadDividedByVolume") => {
            (raw / FEET_TO_MM, "kg/(mm*s3)")
        }
        ("aec.electrical", "powerPerLength") => (raw * FEET_TO_MM, "kg*mm/s3"),
        ("aec.hvac" | "aec.piping", "viscosity") => (raw / FEET_TO_MM, "kg/(mm*s)"),
        ("aec.hvac", "airFlowDividedByCoolingLoad" | "flowPerPower") => {
            (raw * FEET_TO_MM, "mm*s2/kg")
        }
        ("aec.hvac", "areaDividedByCoolingLoad" | "areaDividedByHeatingLoad") => (raw, "s3/kg"),
        ("aec.structural", "areaForceScale") => (raw * SQ_FT_TO_SQ_MM, "mm2*s2/kg"),
        ("aec.structural", "linearForceScale") => (raw * FEET_TO_MM, "mm*s2/kg"),
        ("aec.structural", "forceScale" | "linearMomentScale") => (raw, "s2/kg"),
        ("aec.structural", "momentScale") => (raw / FEET_TO_MM, "s2/(kg*mm)"),
        ("aec.structural", "rotationalLineSpringCoefficient") => {
            (raw * FEET_TO_MM, "kg*mm/(rad*s2)")
        }
        ("aec.structural", "rotationalPointSpringCoefficient") => {
            (raw * SQ_FT_TO_SQ_MM, "kg*mm2/(rad*s2)")
        }

        // Electrical and lighting (SI with explicit unit label)
        ("aec.electrical", "potential") => (raw * SQ_FT_TO_SQ_M, "V"),
        ("aec.electrical", "current") => (raw, "A"),
        ("aec.electrical", "apparentPower") => (raw * SQ_FT_TO_SQ_M, "VA"),
        ("aec.electrical", "apparentPowerDensity") => (raw, "VA/m2"),
        ("aec.electrical", "resistivity") => (raw * CU_FT_TO_CU_M, "ohm*m"),
        ("aec.electrical", "colorTemperature")
        | ("aec.electrical" | "aec.hvac" | "aec.piping", "temperature" | "temperatureDifference") => {
            (raw, "K")
        }
        ("aec.electrical", "illuminance") => (raw / SQ_FT_TO_SQ_M, "lx"),
        ("aec.electrical", "luminance") => (raw / SQ_FT_TO_SQ_M, "cd/m2"),
        ("aec.electrical", "luminousFlux") => (raw, "lm"),
        ("aec.electrical", "luminousIntensity") => (raw, "cd"),
        ("aec.electrical", "efficacy") => (raw / SQ_FT_TO_SQ_M, "lm/W"),

        // Thermal and energy (SI with explicit unit label)
        ("aec.energy", "heatTransferCoefficient") => (raw, "W/(m2*K)"),
        ("aec.energy", "heatCapacityPerArea") => (raw, "J/(m2*K)"),
        ("aec.energy", "thermalConductivity") => (raw * FOOT_TO_M, "W/(m*K)"),
        ("aec.energy", "specificHeat") => (raw * SQ_FT_TO_SQ_M, "J/(kg*K)"),
        ("aec.energy", "specificHeatOfVaporization") => (raw * SQ_FT_TO_SQ_M, "J/kg"),
        ("aec.energy", "thermalMass") => (raw * SQ_FT_TO_SQ_M, "J/K"),
        ("aec.energy", "thermalResistance") => (raw, "m2*K/W"),
        ("aec.energy", "permeability") => (raw / FOOT_TO_M, "kg/(Pa*s*m2)"),
        ("aec.structural", "thermalExpansionCoefficient") => (raw, "1/K"),

        // Carbon dioxide equivalent (SI with explicit unit label)
        ("aec", "massEquivalent") => (raw, "kgCO2e"),
        ("aec", "massEquivalentPerUnitArea") => (raw / SQ_FT_TO_SQ_M, "kgCO2e/m2"),
        ("aec", "massEquivalentPerUnitLength") => (raw / FOOT_TO_M, "kgCO2e/m"),
        ("aec", "massEquivalentPerUnitMass") => (raw, "kgCO2e/kg"),
        ("aec", "massEquivalentPerUnitPower") => (raw / SQ_FT_TO_SQ_M, "kgCO2e/J"),
        ("aec", "massEquivalentPerUnitVolume") => (raw / CU_FT_TO_CU_M, "kgCO2e/m3"),

        // Currency rates
        ("measurable", "currency") => (raw, "currency"),
        ("aec", "costPerArea") => (raw / SQ_FT_TO_SQ_M, "currency/m2"),
        ("aec.electrical", "costRateEnergy") => (raw / SQ_FT_TO_SQ_M, "currency/J"),
        ("aec.electrical", "costRatePower") => (raw / SQ_FT_TO_SQ_M, "currency/W"),

        // Dimensionless numbers, factors, and slopes
        ("aec", "number" | "slope")
        | ("aec.hvac", "factor" | "slope")
        | ("aec.piping", "slope")
        | ("aec.electrical", "demandFactor")
        | ("aec.energy", "thermalGradientCoefficientForMoistureCapacity") => (raw, ""),

        _ => return None,
    };
    Some(pair)
}

/// Handles a `UnitsElem` record, retaining the project-level units
/// (`m_famId == -1` or unset) and falling back to the sole family record when
/// decoding a family document.
pub(crate) fn handle_units_elem(elem: &ElementSummary, graph: &ObjectGraph, model: &mut RvtModel) {
    let Some(root) = graph.root() else {
        return;
    };
    let owner_fam = root
        .field("m_famId")
        .and_then(FieldValue::as_elem_id)
        .filter(|&v| v != -1);
    let is_family_owned = owner_fam.is_some();

    let Some(units_obj) = root.field("m_units").and_then(FieldValue::as_obj) else {
        return;
    };

    let universal_system = units_obj.i64_field("m_universalUnitSystem");
    let decimal_symbol = units_obj.i64_field("m_decimalSymbol");
    let digit_grouping_symbol = units_obj.i64_field("m_digitGroupingSymbol");
    let digit_grouping_amount = units_obj.i64_field("m_digitGroupingAmount");

    let mut specs = BTreeMap::new();
    let mut legacy_entry_count = None;
    let mut legacy_length_display_unit = None;

    if let Some(entries) = units_obj.array_field("m_formatOptionsMap") {
        for pair in entries {
            let Some(pair_obj) = pair.as_obj() else {
                continue;
            };
            let Some(spec) = pair_obj
                .get("first")
                .and_then(|v| v.get("m_typeId"))
                .and_then(FieldValue::as_str)
            else {
                continue;
            };
            let Some(fmt) = pair_obj.get("second").and_then(FieldValue::as_obj) else {
                continue;
            };
            let Some(unit) = fmt
                .get("m_unitTypeId")
                .and_then(|v| v.get("m_typeId"))
                .and_then(FieldValue::as_str)
            else {
                continue;
            };
            let symbol = fmt
                .get("m_symbolTypeId")
                .and_then(|v| v.get("m_typeId"))
                .and_then(FieldValue::as_str)
                .unwrap_or_default()
                .to_owned();
            specs.insert(
                spec.to_owned(),
                DisplayUnitEntry {
                    unit: unit.to_owned(),
                    symbol,
                    accuracy: fmt.f64_field("m_accuracy"),
                    rounding_method: fmt.i64_field("m_roundingMethod"),
                },
            );
        }
    } else if let Some(arr) = units_obj.array_field("m_formatOptionsArr") {
        legacy_entry_count = Some(arr.len());
        if let Some(first_ptr) = arr.first().and_then(FieldValue::as_ptr) {
            if let Some(idx) = graph.follow(0, first_ptr) {
                if let Some(fmt_obj) = graph.objects.get(idx) {
                    legacy_length_display_unit = fmt_obj.fields.i64_field("m_displayUnits");
                }
            }
        }
    }

    let entry = ProjectUnitsEntry {
        element_id: elem.id,
        is_family_owned,
        specs,
        universal_system,
        decimal_symbol,
        digit_grouping_symbol,
        digit_grouping_amount,
        legacy_entry_count,
        legacy_length_display_unit,
    };

    match &model.project_units {
        None => model.project_units = Some(entry),
        Some(existing) if existing.is_family_owned && !entry.is_family_owned => {
            model.project_units = Some(entry);
        }
        Some(_) => {}
    }
}
