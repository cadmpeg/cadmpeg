// SPDX-License-Identifier: Apache-2.0
//! Conservative extraction of proven semantic PMI forms from PRC markup types
//! and tokenized text runs. Any form outside these fixed patterns stays
//! presentation-only.
//!
//! The file states no unit for the numbers in markup text, so no length is
//! lowered; an angle carries its degree sign.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use cadmpeg_core::text::NonBlankString;
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::options::NativeOptions;
use cadmpeg_ir::design::parameter::Tolerance;
use cadmpeg_ir::pmi::modifiers::{DatumModifier, ToleranceModifier};
use cadmpeg_ir::pmi::stated::StatedTolerance;
use cadmpeg_ir::pmi::{
    GeometricToleranceKind, PmiDimension, PmiDimensionKind, PmiQuantity, PmiValue,
};

use super::kinds::{MarkupKind, MarkupSubtype};

/// A single parsed segment of a geometric-tolerance feature-control frame.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct ParsedGdtSegment {
    pub(crate) kind: GeometricToleranceKind,
    pub(crate) diameter_zone: bool,
    pub(crate) modifiers: Vec<ToleranceModifier>,
    /// Ordered datum compartments; each compartment lists `(label, modifiers)`.
    pub(crate) datum_compartments: Vec<Vec<(String, Vec<DatumModifier>)>>,
}

/// Semantic PMI proven directly from markup type/subtype and text tokens.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum ParsedSemantic {
    Datum {
        identification: NonBlankString,
    },
    GeometricTolerance(Vec<ParsedGdtSegment>),
    Dimension {
        dimension: Box<PmiDimension>,
        /// The stated values that no member of the dimension holds.
        native_options: NativeOptions,
    },
}

/// Attempts to parse proven semantic PMI from a markup's kind, subtype, and
/// ordered text runs. Returns `None` whenever the text does not match a fixed,
/// unambiguous form.
pub(super) fn parse_semantic(
    kind: MarkupKind,
    subtype: MarkupSubtype,
    tokens: &[String],
) -> Option<ParsedSemantic> {
    let clean: Vec<&str> = tokens
        .iter()
        .map(|s| s.trim())
        .filter(|s| !s.is_empty())
        .collect();
    if clean.is_empty() {
        return None;
    }
    match (kind, subtype) {
        (MarkupKind::Datum, MarkupSubtype::DatumIdent) => parse_datum(&clean),
        (MarkupKind::Gdt, MarkupSubtype::GdtFcf) => parse_gdt_fcf(&clean),
        (MarkupKind::Dimension, sub) => parse_dimension(sub, &clean),
        _ => None,
    }
}

fn parse_datum(tokens: &[&str]) -> Option<ParsedSemantic> {
    if tokens.len() != 1 {
        return None;
    }
    let label = tokens[0];
    if label.is_empty() || label.len() > 2 || !label.bytes().all(|b| b.is_ascii_uppercase()) {
        return None;
    }
    Some(ParsedSemantic::Datum {
        identification: NonBlankString::new(label)?,
    })
}

fn parse_gdt_kind(token: &str) -> Option<GeometricToleranceKind> {
    match token {
        "⎯" | "⏤" => Some(GeometricToleranceKind::Straightness),
        "⏥" => Some(GeometricToleranceKind::Flatness),
        "○" | "◯" => Some(GeometricToleranceKind::Roundness),
        "⌭" => Some(GeometricToleranceKind::Cylindricity),
        "⌒" => Some(GeometricToleranceKind::LineProfile),
        "⌓" => Some(GeometricToleranceKind::SurfaceProfile),
        "∠" => Some(GeometricToleranceKind::Angularity),
        "⟂" => Some(GeometricToleranceKind::Perpendicularity),
        "∥" => Some(GeometricToleranceKind::Parallelism),
        "⌖" => Some(GeometricToleranceKind::Position),
        "◎" => Some(GeometricToleranceKind::Concentricity),
        "⌯" => Some(GeometricToleranceKind::Symmetry),
        "↗" => Some(GeometricToleranceKind::CircularRunout),
        "⌰" => Some(GeometricToleranceKind::TotalRunout),
        _ => None,
    }
}

fn parse_tol_modifier(token: &str) -> Option<ToleranceModifier> {
    match token {
        "Ⓜ" => Some(ToleranceModifier::MaximumMaterialRequirement),
        "Ⓛ" => Some(ToleranceModifier::LeastMaterialRequirement),
        "Ⓕ" => Some(ToleranceModifier::FreeState),
        "Ⓣ" => Some(ToleranceModifier::TangentPlane),
        "Ⓟ" => Some(ToleranceModifier::ProjectedZone { length: None }),
        _ => None,
    }
}

fn parse_datum_modifier(token: &str) -> Option<DatumModifier> {
    match token {
        "Ⓜ" => Some(DatumModifier::MaximumMaterialRequirement),
        "Ⓛ" => Some(DatumModifier::LeastMaterialRequirement),
        "Ⓕ" => Some(DatumModifier::FreeState),
        _ => None,
    }
}

fn parse_datum_compartment(token: &str) -> Option<Vec<String>> {
    let mut out = Vec::new();
    for part in token.split('-') {
        if part.is_empty() || part.len() > 2 || !part.bytes().all(|b| b.is_ascii_uppercase()) {
            return None;
        }
        out.push(part.to_owned());
    }
    (!out.is_empty()).then_some(out)
}

fn parse_gdt_fcf(tokens: &[&str]) -> Option<ParsedSemantic> {
    let mut segments = Vec::new();
    let mut idx = 0usize;
    while idx < tokens.len() {
        let kind = parse_gdt_kind(tokens.get(idx)?)?;
        idx = idx.checked_add(1)?;
        let mut diameter_zone = false;
        if let Some(&"⌀" | &"Ø") = tokens.get(idx) {
            diameter_zone = true;
            idx = idx.checked_add(1)?;
        }
        parse_decimal(tokens.get(idx)?)?;
        idx = idx.checked_add(1)?;
        let mut modifiers = Vec::new();
        while let Some(tok) = tokens.get(idx) {
            if let Some(m) = parse_tol_modifier(tok) {
                modifiers.push(m);
                idx = idx.checked_add(1)?;
            } else {
                break;
            }
        }
        let mut datum_compartments: Vec<Vec<(String, Vec<DatumModifier>)>> = Vec::new();
        while let Some(&tok) = tokens.get(idx) {
            if parse_gdt_kind(tok).is_some() {
                break;
            }
            let labels = parse_datum_compartment(tok)?;
            idx = idx.checked_add(1)?;
            let mut dmods = Vec::new();
            while let Some(&mtok) = tokens.get(idx) {
                if let Some(dm) = parse_datum_modifier(mtok) {
                    dmods.push(dm);
                    idx = idx.checked_add(1)?;
                } else {
                    break;
                }
            }
            let mut comp = Vec::new();
            for (i, label) in labels.into_iter().enumerate() {
                let mods = if i == 0 && labels_len_is_one(tok) {
                    dmods.clone()
                } else {
                    Vec::new()
                };
                comp.push((label, mods));
            }
            if labels_len_is_one(tok) {
                // Single datum received modifiers above.
            } else if !dmods.is_empty() {
                if let Some(last) = comp.last_mut() {
                    last.1 = dmods;
                }
            }
            datum_compartments.push(comp);
        }
        segments.push(ParsedGdtSegment {
            kind,
            diameter_zone,
            modifiers,
            datum_compartments,
        });
    }
    (!segments.is_empty()).then_some(ParsedSemantic::GeometricTolerance(segments))
}

fn labels_len_is_one(token: &str) -> bool {
    !token.contains('-')
}

fn parse_dimension(subtype: MarkupSubtype, tokens: &[&str]) -> Option<ParsedSemantic> {
    let (dim_kind, is_angle) = match subtype {
        MarkupSubtype::DimensionDistance
        | MarkupSubtype::DimensionDistanceOffset
        | MarkupSubtype::DimensionDistanceCumulate
        | MarkupSubtype::DimensionLength => (PmiDimensionKind::Linear, false),
        MarkupSubtype::DimensionRadius
        | MarkupSubtype::DimensionRadiusTangent
        | MarkupSubtype::DimensionRadiusCylinder
        | MarkupSubtype::DimensionRadiusEdge => (PmiDimensionKind::Radius, false),
        MarkupSubtype::DimensionDiameter
        | MarkupSubtype::DimensionDiameterTangent
        | MarkupSubtype::DimensionDiameterCylinder
        | MarkupSubtype::DimensionDiameterEdge
        | MarkupSubtype::DimensionDiameterCone => (PmiDimensionKind::Diameter, false),
        MarkupSubtype::DimensionAngle => (PmiDimensionKind::Angular, true),
        _ => return None,
    };

    let mut idx = 0usize;
    if let Some(&tok) = tokens.get(idx) {
        if is_repeat_prefix(tok) {
            idx = idx.checked_add(1)?;
        }
    }
    if let Some(&tok) = tokens.get(idx) {
        if matches!(tok, "⌀" | "Ø" | "R" | "SR" | "S⌀") {
            idx = idx.checked_add(1)?;
        }
    }
    let nom_tok = *tokens.get(idx)?;
    if let Some((glued_nom, glued_tol)) = split_glued_sym_tolerance(nom_tok) {
        if tokens.len().checked_sub(idx) != Some(1) {
            return None;
        }
        let (nom_raw, saw_deg) = strip_degree(glued_nom);
        if is_angle && !saw_deg {
            return None;
        }
        let nominal_scalar = parse_decimal(nom_raw)?;
        if !nominal_scalar.is_finite() || nominal_scalar < 0.0 {
            return None;
        }
        let unit_scale = if is_angle {
            std::f64::consts::PI / 180.0
        } else {
            1.0
        };
        let quantity = if is_angle {
            PmiQuantity::Angle
        } else {
            PmiQuantity::Length
        };
        let nominal_val = PmiValue::new(nominal_scalar * unit_scale, quantity)?;
        let tolerance = parse_sym_value(glued_tol, is_angle, unit_scale, quantity)?;
        return Some(dimension(&dim_kind, is_angle, nominal_val, Some(tolerance)));
    }
    let (nom_raw, saw_deg) = strip_degree(nom_tok);
    if is_angle && !saw_deg {
        return None;
    }
    let nominal_scalar = parse_decimal(nom_raw)?;
    if !nominal_scalar.is_finite() || nominal_scalar < 0.0 {
        return None;
    }
    let unit_scale = if is_angle {
        std::f64::consts::PI / 180.0
    } else {
        1.0
    };
    let quantity = if is_angle {
        PmiQuantity::Angle
    } else {
        PmiQuantity::Length
    };
    let nominal_val = PmiValue::new(nominal_scalar * unit_scale, quantity)?;
    idx = idx.checked_add(1)?;

    let rest = &tokens[idx..];
    let tolerance = parse_dimension_tolerance(rest, is_angle, unit_scale, quantity)?;
    Some(dimension(&dim_kind, is_angle, nominal_val, tolerance))
}

/// The record of a dimension of `kind`. Only an angle states the unit of its
/// numbers, so a length keeps neither its value nor its tolerance.
fn dimension(
    kind: &PmiDimensionKind,
    is_angle: bool,
    nominal: PmiValue,
    stated: Option<StatedTolerance>,
) -> ParsedSemantic {
    let mut dimension = PmiDimension::new(kind.clone());
    let mut native_options = NativeOptions::new();
    if is_angle {
        dimension.nominal = Some(Dimension::Literal(nominal));
        if let Some(stated) = stated {
            dimension.tolerance = stated.deviations(Some(nominal)).map(Tolerance::Deviations);
            if dimension.tolerance.is_none() {
                native_options.extend(stated.options(&cadmpeg_ir::codec_id!("prc")));
            }
        }
    }
    ParsedSemantic::Dimension {
        dimension: Box::new(dimension),
        native_options,
    }
}

/// What the text after a nominal value states. `None` for a text that is no
/// tolerance, and `Some(None)` where nothing follows.
fn parse_dimension_tolerance(
    rest: &[&str],
    is_angle: bool,
    unit_scale: f64,
    quantity: PmiQuantity,
) -> Option<Option<StatedTolerance>> {
    // Strip trailing simple repeat qualifiers only; keep fits (e.g. H9) out of
    // semantic lowering so they stay intact as presentation text.
    let mut core = rest;
    while let Some((&last, head)) = core.split_last() {
        if !(matches!(last, "TYP" | "REF") || is_place_count(last)) {
            break;
        }
        core = head;
    }
    match *core {
        [] => Some(None),
        [token] => {
            // Handle tokens like "+/-0.001 2PL" or "±.005" or "+/-.001".
            let parts: Vec<&str> = token.split_whitespace().collect();
            let token = match parts[..] {
                [value, count] if is_place_count(count) => value,
                _ => token,
            };
            let value = token
                .strip_prefix('±')
                .or_else(|| token.strip_prefix("+/-"))?;
            parse_sym_value(value, is_angle, unit_scale, quantity).map(Some)
        }
        ["±" | "+/-", value] => parse_sym_value(value, is_angle, unit_scale, quantity).map(Some),
        [first, second] => {
            let value =
                |token| PmiValue::new(parse_signed_value(token, is_angle, unit_scale)?, quantity);
            Some(Some(StatedTolerance::Deviations {
                lower: value(first)?,
                upper: value(second)?,
            }))
        }
        _ => None,
    }
}

fn parse_sym_value(
    tok: &str,
    is_angle: bool,
    unit_scale: f64,
    quantity: PmiQuantity,
) -> Option<StatedTolerance> {
    let (clean, saw_deg) = strip_degree(tok);
    if is_angle && !saw_deg {
        return None;
    }
    let mag = parse_decimal(clean)?;
    if !mag.is_finite() || mag <= 0.0 {
        return None;
    }
    let scaled = mag * unit_scale;
    Some(StatedTolerance::Deviations {
        lower: PmiValue::new(-scaled, quantity)?,
        upper: PmiValue::new(scaled, quantity)?,
    })
}

fn parse_signed_value(tok: &str, is_angle: bool, unit_scale: f64) -> Option<f64> {
    let (clean, saw_deg) = strip_degree(tok);
    if is_angle && !saw_deg {
        return None;
    }
    let val = if let Some(s) = clean.strip_prefix('+') {
        parse_decimal(s)?
    } else if let Some(s) = clean.strip_prefix('-') {
        -parse_decimal(s)?
    } else if clean == "0" {
        0.0
    } else {
        return None;
    };
    let scaled = val * unit_scale;
    scaled.is_finite().then_some(scaled)
}

fn parse_decimal(tok: &str) -> Option<f64> {
    if tok.is_empty() {
        return None;
    }
    let normalized = if tok.contains(',') && !tok.contains('.') {
        tok.replace(',', ".")
    } else {
        tok.to_owned()
    };
    let bytes = normalized.as_bytes();
    let mut digits = 0usize;
    let mut dots = 0usize;
    for &b in bytes {
        if b.is_ascii_digit() {
            digits = digits.checked_add(1)?;
        } else if b == b'.' {
            dots = dots.checked_add(1)?;
            if dots > 1 {
                return None;
            }
        } else {
            return None;
        }
    }
    if digits == 0 {
        return None;
    }
    normalized.parse::<f64>().ok().filter(|v| v.is_finite())
}

fn split_glued_sym_tolerance(tok: &str) -> Option<(&str, &str)> {
    if let Some((lhs, rhs)) = tok.split_once('±') {
        return (!lhs.is_empty() && !rhs.is_empty()).then_some((lhs, rhs));
    }
    if let Some((lhs, rhs)) = tok.split_once("+/-") {
        return (!lhs.is_empty() && !rhs.is_empty()).then_some((lhs, rhs));
    }
    None
}

fn strip_degree(tok: &str) -> (&str, bool) {
    match tok.strip_suffix('°') {
        Some(rest) => (rest, true),
        None => (tok, false),
    }
}

fn is_repeat_prefix(tok: &str) -> bool {
    let Some(num) = tok.strip_suffix('x').or_else(|| tok.strip_suffix('X')) else {
        return false;
    };
    !num.is_empty() && num.bytes().all(|b| b.is_ascii_digit())
}

fn is_place_count(tok: &str) -> bool {
    if let Some(num) = tok.strip_suffix("PL") {
        return !num.is_empty() && num.bytes().all(|b| b.is_ascii_digit());
    }
    is_repeat_prefix(tok)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s(list: &[&str]) -> Vec<String> {
        list.iter().map(|t| (*t).to_owned()).collect()
    }

    #[test]
    fn parses_datum_gdt_and_dimension_proven_forms() {
        assert_eq!(
            parse_semantic(MarkupKind::Datum, MarkupSubtype::DatumIdent, &s(&["A"])),
            Some(ParsedSemantic::Datum {
                identification: NonBlankString::new("A").expect("datum"),
            })
        );
        let gdt = parse_semantic(
            MarkupKind::Gdt,
            MarkupSubtype::GdtFcf,
            &s(&["⌖", "⌀", "0,05", "C", "Ⓜ", "B", "Ⓜ", "⟂", "0.02", "B"]),
        );
        let Some(ParsedSemantic::GeometricTolerance(segs)) = gdt else {
            panic!("expected gdt");
        };
        assert_eq!(segs.len(), 2);
        assert_eq!(segs[0].kind, GeometricToleranceKind::Position);
        assert!(segs[0].diameter_zone);
        assert_eq!(segs[0].datum_compartments.len(), 2);
        assert_eq!(segs[1].kind, GeometricToleranceKind::Perpendicularity);

        let dim = parse_semantic(
            MarkupKind::Dimension,
            MarkupSubtype::DimensionDiameter,
            &s(&["⌀", ".125", "±.005", " 6X"]),
        );
        let Some(ParsedSemantic::Dimension { dimension: dim, .. }) = dim else {
            panic!("expected dimension");
        };
        assert_eq!(dim.dimension, PmiDimensionKind::Diameter);
        assert!(dim.literal_nominal().is_none());
        assert!(dim.tolerance.is_none());

        let glued_lin = parse_semantic(
            MarkupKind::Dimension,
            MarkupSubtype::DimensionLength,
            &s(&["    7.25±0.010    "]),
        );
        let Some(ParsedSemantic::Dimension {
            dimension: glued_lin,
            ..
        }) = glued_lin
        else {
            panic!("expected glued linear dimension");
        };
        assert!(glued_lin.literal_nominal().is_none());

        let glued_ang = parse_semantic(
            MarkupKind::Dimension,
            MarkupSubtype::DimensionAngle,
            &s(&["    89°±0.250°    "]),
        );
        let Some(ParsedSemantic::Dimension {
            dimension: glued_ang,
            ..
        }) = glued_ang
        else {
            panic!("expected glued angular dimension");
        };
        assert_eq!(glued_ang.dimension, PmiDimensionKind::Angular);
        assert!(
            (glued_ang.literal_nominal().unwrap().value.get()
                - 89.0 * std::f64::consts::PI / 180.0)
                .abs()
                < 1e-12
        );
    }

    #[test]
    fn a_pair_of_equal_deviations_stays_in_the_native_options() {
        let parsed = parse_semantic(
            MarkupKind::Dimension,
            MarkupSubtype::DimensionAngle,
            &s(&["89°", "+0.5°", "+0.5°"]),
        );
        let Some(ParsedSemantic::Dimension {
            dimension,
            native_options,
        }) = parsed
        else {
            panic!("expected an angular dimension");
        };
        assert!(dimension.tolerance.is_none());
        assert_eq!(
            native_options
                .keys()
                .map(|name| name.as_str())
                .collect::<Vec<_>>(),
            ["prc:lower_deviation", "prc:upper_deviation"]
        );
    }

    #[test]
    fn leaves_fits_threads_and_unproven_forms_as_none() {
        assert!(parse_semantic(
            MarkupKind::Dimension,
            MarkupSubtype::DimensionDiameter,
            &s(&["2x", "⌀", "9", "H9"]),
        )
        .is_none());
        assert!(parse_semantic(
            MarkupKind::Dimension,
            MarkupSubtype::DimensionDiameter,
            &s(&["4x", "M8x1"]),
        )
        .is_none());
        assert!(
            parse_semantic(MarkupKind::Roughness, MarkupSubtype::None, &s(&["1.6"]),).is_none()
        );
    }
}
