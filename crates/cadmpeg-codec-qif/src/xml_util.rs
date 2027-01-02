// SPDX-License-Identifier: Apache-2.0
//! Shared bounded XML field and unit conversion helpers for QIF parsers.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]
#![cfg_attr(not(test), deny(clippy::disallowed_methods))]
#![cfg_attr(not(test), deny(clippy::indexing_slicing))]

use cadmpeg_ir::design::units::UnitSymbol;
use cadmpeg_ir::scalar::Magnification;
use roxmltree::Node;

const UNIT_FACTOR_REL_TOL: f64 = 1.0e-9;

// resource-cap: MAX_PRODUCT_NODES = 4
pub(crate) const MAX_PRODUCT_NODES: usize = 65_536;

pub(crate) fn parse_unit_fields(
    node: Node<'_, '_>,
) -> (Option<String>, Option<String>, Option<f64>) {
    let mut si_name = None;
    let mut unit_name = None;
    let mut factor = None;
    for child in node.children().filter(Node::is_element) {
        match child.tag_name().name() {
            "SIUnitName" => si_name = trimmed_text(child),
            "UnitName" => unit_name = trimmed_text(child),
            "UnitConversion" => {
                for conv_child in child.children().filter(Node::is_element) {
                    if conv_child.tag_name().name() == "Factor" {
                        if let Some(value) =
                            trimmed_text(conv_child).and_then(|s| parse_positive_f64(&s))
                        {
                            factor = Some(value);
                        }
                    }
                }
            }
            _ => {}
        }
    }
    (si_name, unit_name, factor)
}

pub(crate) fn resolve_linear_symbol(name: &str) -> Option<UnitSymbol> {
    let lower = name.trim().to_ascii_lowercase();
    match lower.as_str() {
        "nm" | "nanometer" | "nanometers" | "nanometre" | "nanometres" => Some(UnitSymbol::Nm),
        "um" | "µm" | "micrometer" | "micrometers" | "micrometre" | "micrometres" | "micron" => {
            Some(UnitSymbol::Um)
        }
        "mm" | "millimeter" | "millimeters" | "millimetre" | "millimetres" => Some(UnitSymbol::Mm),
        "cm" | "centimeter" | "centimeters" | "centimetre" | "centimetres" => Some(UnitSymbol::Cm),
        "m" | "meter" | "meters" | "metre" | "metres" => Some(UnitSymbol::M),
        "km" | "kilometer" | "kilometers" | "kilometre" | "kilometres" => Some(UnitSymbol::Km),
        "in" | "inch" | "inches" => Some(UnitSymbol::In),
        "ft" | "foot" | "feet" => Some(UnitSymbol::Ft),
        "yd" | "yard" | "yards" => Some(UnitSymbol::Yd),
        "mi" | "mile" | "miles" => Some(UnitSymbol::Mi),
        _ => None,
    }
}

pub(crate) fn infer_linear_symbol_from_meters(meters_per_unit: f64) -> Option<UnitSymbol> {
    const CANDIDATES: [UnitSymbol; 6] = [
        UnitSymbol::Mm,
        UnitSymbol::M,
        UnitSymbol::In,
        UnitSymbol::Cm,
        UnitSymbol::Ft,
        UnitSymbol::Um,
    ];
    for symbol in CANDIDATES {
        let reference = symbol.canonical().0 / Magnification::MILLIMETERS_PER_METER.get();
        if (meters_per_unit - reference).abs() <= reference * UNIT_FACTOR_REL_TOL {
            return Some(symbol);
        }
    }
    None
}

pub(crate) fn resolve_linear_mm_per_unit(
    si_unit_name: Option<&str>,
    unit_name: Option<&str>,
    factor: Option<f64>,
) -> Option<f64> {
    if let Some(factor) = factor {
        let si_mm = match si_unit_name
            .map(|s| s.trim().to_ascii_lowercase())
            .as_deref()
        {
            None | Some("m" | "meter" | "meters" | "metre" | "metres") => {
                UnitSymbol::M.canonical().0
            }
            Some("mm" | "millimeter" | "millimeters" | "millimetre" | "millimetres") => {
                UnitSymbol::Mm.canonical().0
            }
            Some("cm" | "centimeter" | "centimeters" | "centimetre" | "centimetres") => {
                UnitSymbol::Cm.canonical().0
            }
            _ => return None,
        };
        let mm = factor * si_mm;
        if mm.is_finite() && mm > 0.0 {
            return Some(mm);
        }
        return None;
    }
    unit_name
        .and_then(resolve_linear_symbol)
        .map(|symbol| symbol.canonical().0)
}

pub(crate) fn resolve_angular_symbol(name: &str) -> Option<UnitSymbol> {
    let lower = name.trim().to_ascii_lowercase();
    match lower.as_str() {
        "rad" | "radian" | "radians" => Some(UnitSymbol::Rad),
        "deg" | "degree" | "degrees" => Some(UnitSymbol::Deg),
        "grad" | "gradian" | "gradians" | "gon" => Some(UnitSymbol::Grad),
        "arcmin" | "minute" | "minutes" => Some(UnitSymbol::Arcmin),
        "arcsec" | "second" | "seconds" => Some(UnitSymbol::Arcsec),
        "rev" | "revolution" | "revolutions" => Some(UnitSymbol::Rev),
        _ => None,
    }
}

pub(crate) fn resolve_angular_rad_per_unit(
    si_unit_name: Option<&str>,
    unit_name: Option<&str>,
    factor: Option<f64>,
) -> Option<f64> {
    if let Some(factor) = factor {
        let si_rad = match si_unit_name
            .map(|s| s.trim().to_ascii_lowercase())
            .as_deref()
        {
            None | Some("rad" | "radian" | "radians") => 1.0,
            _ => return None,
        };
        let rad = factor * si_rad;
        if rad.is_finite() && rad > 0.0 {
            return Some(rad);
        }
        return None;
    }
    unit_name
        .and_then(resolve_angular_symbol)
        .map(|symbol| symbol.canonical().0)
}

pub(crate) fn parse_vec3(text: &str) -> Option<[f64; 3]> {
    let values = parse_f64_list(text, 3)?;
    let [x, y, z] = values.as_slice() else {
        return None;
    };
    Some([*x, *y, *z])
}

pub(crate) fn parse_f64_list(text: &str, expected_max: usize) -> Option<Vec<f64>> {
    let mut out = Vec::new();
    for token in text.split_ascii_whitespace() {
        if out.len() >= expected_max {
            return None;
        }
        out.push(parse_finite_f64(token)?);
    }
    Some(out)
}

pub(crate) fn parse_finite_f64(token: &str) -> Option<f64> {
    let value: f64 = token.trim().parse().ok()?;
    value.is_finite().then_some(value)
}

pub(crate) fn parse_positive_f64(token: &str) -> Option<f64> {
    let value = parse_finite_f64(token)?;
    (value > 0.0).then_some(value)
}

pub(crate) fn parse_xml_bool(text: &str) -> Option<bool> {
    match text.trim() {
        "true" | "1" => Some(true),
        "false" | "0" => Some(false),
        _ => None,
    }
}

pub(crate) fn parse_u64_attr(node: Node<'_, '_>, name: &str) -> Option<u64> {
    node.attribute(name)?.trim().parse::<u64>().ok()
}

pub(crate) fn parse_id_ref_child(node: Node<'_, '_>) -> Option<u64> {
    if let Some(id_node) = node
        .children()
        .filter(Node::is_element)
        .find(|child| child.tag_name().name() == "Id")
    {
        return trimmed_text(id_node)?.parse::<u64>().ok();
    }
    trimmed_text(node)?.parse::<u64>().ok()
}

pub(crate) fn collect_id_list(node: Node<'_, '_>, out: &mut Vec<u64>, capped: &mut bool) {
    for child in node.children().filter(Node::is_element) {
        if child.tag_name().name() == "Id" {
            if out.len() >= MAX_PRODUCT_NODES {
                *capped = true;
                break;
            }
            if let Some(id) = trimmed_text(child).and_then(|s| s.parse::<u64>().ok()) {
                out.push(id);
            }
        }
    }
}

pub(crate) fn trimmed_text(node: Node<'_, '_>) -> Option<String> {
    let text = node.text()?.trim();
    if text.is_empty() {
        None
    } else {
        Some(text.to_owned())
    }
}
