// SPDX-License-Identifier: Apache-2.0
//! Verification of dimension presentations against their semantic nominals.
//!
//! When a presentation depicts a semantic dimension, the STEP writer never
//! infers a value from strokes or meshes and never silently blesses explicit
//! text that conflicts with the semantic nominal. Agreement is checked only
//! when explicit text parses unambiguously as a single numeric value in a
//! compatible unit and symbol prefix.

use std::collections::HashSet;

use cadmpeg_ir::pmi::{
    PmiAnnotation, PmiDimensionKind, PmiQuantity, PmiValue, Presentation, PresentationForm,
};

use super::Writer;
use crate::loss::StepLossCode;

/// Relative tolerance for comparing parsed explicit text against a canonical
/// semantic nominal value. Tight enough that edits such as `35` -> `35.125`
/// or `35.000` -> `35.001` are never silently blessed.
const RELATIVE_AGREEMENT_TOL: f64 = 1.0e-9;

/// Millimetres per international inch.
const MM_PER_INCH: f64 = cadmpeg_ir::design::units::UnitSymbol::In.canonical().0;

/// A written semantic dimension recorded for checking linked presentations.
#[derive(Debug, Clone)]
pub(super) struct WrittenDimension {
    pub(super) kind: PmiDimensionKind,
    pub(super) nominal: Option<PmiValue>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum CheckOutcome {
    Consistent,
    Conflict { text: String },
    Unchecked { reason: &'static str },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Prefix {
    Diameter,
    SphericalDiameter,
    Radius,
    SphericalRadius,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Unit {
    None,
    Millimeter,
    Centimeter,
    Meter,
    Inch,
    Degree,
    Radian,
}

impl Writer<'_, '_> {
    pub(super) fn check_dimension_presentations(
        &mut self,
        annotation: &PmiAnnotation,
        presentation: &Presentation,
        text_written: bool,
    ) {
        let mut seen = HashSet::new();
        let negated = matches!(
            &presentation.form,
            Some(PresentationForm::Dimension(display)) if display.negated == Some(true)
        );
        let source_text = presentation.text.as_deref();
        for semantic in &presentation.semantics {
            let dim_id = semantic.as_str();
            if !seen.insert(dim_id) {
                continue;
            }
            let Some(dimension) = self.dimensions.get(dim_id) else {
                continue;
            };
            let outcome = classify_presentation(dimension, source_text, text_written, negated);
            let pres_id = annotation.id.as_str();
            match outcome {
                CheckOutcome::Consistent => {}
                CheckOutcome::Conflict { text } => {
                    let nominal_text = dimension
                        .nominal
                        .map_or_else(|| "unstated".to_owned(), format_value);
                    self.b.loss(
                        StepLossCode::PmiPresentationTextConflict,
                        format!(
                            "presentation {pres_id} displays explicit text {text:?} which conflicts with semantic dimension {dim_id} (nominal {nominal_text}); association retained"
                        ),
                    );
                }
                CheckOutcome::Unchecked { reason } => {
                    let nominal_clause = dimension
                        .nominal
                        .map(|value| format!(" (nominal {})", format_value(value)))
                        .unwrap_or_default();
                    self.b.loss(
                        StepLossCode::PmiPresentationUnchecked,
                        format!(
                            "presentation {pres_id} depicts semantic dimension {dim_id}{nominal_clause}; {reason} (association retained)"
                        ),
                    );
                }
            }
        }
    }
}

pub(super) fn classify_presentation(
    dimension: &WrittenDimension,
    source_text: Option<&str>,
    text_written: bool,
    negated: bool,
) -> CheckOutcome {
    let Some(nominal) = dimension.nominal else {
        return CheckOutcome::Unchecked {
            reason: "the semantic dimension states no nominal value",
        };
    };
    let Some(raw_text) = source_text else {
        return CheckOutcome::Unchecked {
            reason: "the presentation has no explicit text label (stroke or mesh geometry only); no value is inferred from strokes",
        };
    };
    if negated {
        return CheckOutcome::Unchecked {
            reason: "the presentation marks its displayed value as negated",
        };
    }
    let trimmed = raw_text.trim();
    if trimmed.is_empty() || trimmed.contains(['\n', '\r']) {
        return CheckOutcome::Unchecked {
            reason: "its explicit text is empty or multi-line and cannot be verified against a single nominal",
        };
    }
    let (prefix, after_prefix) = split_prefix(trimmed);
    if prefix.is_some_and(|prefix| !prefix_compatible(prefix, &dimension.kind)) {
        return CheckOutcome::Unchecked {
            reason: "its explicit text prefix does not match the semantic dimension kind",
        };
    }
    let Some((value, rest)) = parse_leading_number(after_prefix.trim_start()) else {
        return CheckOutcome::Unchecked {
            reason: "its explicit text does not parse as a single numeric value",
        };
    };
    let Some(unit) = parse_unit(rest.trim()) else {
        return CheckOutcome::Unchecked {
            reason: "its explicit text contains extra tokens or an unrecognized unit",
        };
    };
    let Some(shown) = to_canonical(value, unit, nominal.quantity) else {
        return CheckOutcome::Unchecked {
            reason: "its explicit text unit is incompatible with the semantic dimension quantity",
        };
    };
    let expected = nominal.value.get();
    let scale = 1.0_f64.max(expected.abs()).max(shown.abs());
    let agrees = (shown - expected).abs() <= RELATIVE_AGREEMENT_TOL * scale;
    if !agrees {
        return CheckOutcome::Conflict {
            text: raw_text.to_owned(),
        };
    }
    if !text_written {
        return CheckOutcome::Unchecked {
            reason: "its explicit text was not written to STEP, leaving only geometry whose agreement cannot be verified",
        };
    }
    CheckOutcome::Consistent
}

fn split_prefix(text: &str) -> (Option<Prefix>, &str) {
    const PREFIXES: &[(&str, Prefix)] = &[
        ("SØ", Prefix::SphericalDiameter),
        ("Sø", Prefix::SphericalDiameter),
        ("S⌀", Prefix::SphericalDiameter),
        ("S∅", Prefix::SphericalDiameter),
        ("SR", Prefix::SphericalRadius),
        ("Ø", Prefix::Diameter),
        ("ø", Prefix::Diameter),
        ("⌀", Prefix::Diameter),
        ("∅", Prefix::Diameter),
        ("R", Prefix::Radius),
    ];
    for &(token, prefix) in PREFIXES {
        if let Some(rest) = text.strip_prefix(token) {
            return (Some(prefix), rest);
        }
    }
    (None, text)
}

fn prefix_compatible(prefix: Prefix, kind: &PmiDimensionKind) -> bool {
    match prefix {
        Prefix::Diameter => matches!(
            kind,
            PmiDimensionKind::Diameter
                | PmiDimensionKind::Size
                | PmiDimensionKind::Linear
                | PmiDimensionKind::Extent
                | PmiDimensionKind::Location
                | PmiDimensionKind::DirectedLocation
                | PmiDimensionKind::Native(_)
        ),
        Prefix::SphericalDiameter => matches!(
            kind,
            PmiDimensionKind::SphericalDiameter
                | PmiDimensionKind::Size
                | PmiDimensionKind::Linear
                | PmiDimensionKind::Extent
                | PmiDimensionKind::Native(_)
        ),
        Prefix::Radius => matches!(
            kind,
            PmiDimensionKind::Radius
                | PmiDimensionKind::Size
                | PmiDimensionKind::Linear
                | PmiDimensionKind::Extent
                | PmiDimensionKind::Location
                | PmiDimensionKind::DirectedLocation
                | PmiDimensionKind::Native(_)
        ),
        Prefix::SphericalRadius => matches!(
            kind,
            PmiDimensionKind::SphericalRadius
                | PmiDimensionKind::Size
                | PmiDimensionKind::Linear
                | PmiDimensionKind::Extent
                | PmiDimensionKind::Native(_)
        ),
    }
}

/// Parses a strict finite real prefix matching
/// `[+-]?([0-9]+(\.[0-9]*)?|\.[0-9]+)([eE][+-]?[0-9]+)?`.
fn parse_leading_number(text: &str) -> Option<(f64, &str)> {
    let bytes = text.as_bytes();
    let mut i = 0;
    if matches!(bytes.get(i), Some(b'+' | b'-')) {
        i += 1;
    }
    let mut digits = 0_usize;
    while matches!(bytes.get(i), Some(b'0'..=b'9')) {
        i += 1;
        digits += 1;
    }
    if bytes.get(i) == Some(&b'.') {
        i += 1;
        while matches!(bytes.get(i), Some(b'0'..=b'9')) {
            i += 1;
            digits += 1;
        }
    }
    if digits == 0 {
        return None;
    }
    if matches!(bytes.get(i), Some(b'e' | b'E')) {
        let exp_start = i;
        i += 1;
        if matches!(bytes.get(i), Some(b'+' | b'-')) {
            i += 1;
        }
        let exp_digits_start = i;
        while matches!(bytes.get(i), Some(b'0'..=b'9')) {
            i += 1;
        }
        if i == exp_digits_start {
            // Do not consume a dangling exponent letter (leave it in `rest`
            // so `parse_unit` rejects it).
            i = exp_start;
        }
    }
    let value = text[..i].parse::<f64>().ok()?;
    value.is_finite().then_some((value, &text[i..]))
}

fn parse_unit(text: &str) -> Option<Unit> {
    match text {
        "" => Some(Unit::None),
        "mm" => Some(Unit::Millimeter),
        "cm" => Some(Unit::Centimeter),
        "m" => Some(Unit::Meter),
        "in" | "\"" => Some(Unit::Inch),
        "°" | "deg" => Some(Unit::Degree),
        "rad" => Some(Unit::Radian),
        _ => None,
    }
}

fn to_canonical(value: f64, unit: Unit, quantity: PmiQuantity) -> Option<f64> {
    match quantity {
        PmiQuantity::Length => match unit {
            Unit::None | Unit::Millimeter => Some(value),
            Unit::Centimeter => {
                Some(value * cadmpeg_ir::design::units::UnitSymbol::Cm.canonical().0)
            }
            Unit::Meter => Some(value * cadmpeg_ir::design::units::UnitSymbol::M.canonical().0),
            Unit::Inch => Some(value * MM_PER_INCH),
            Unit::Degree | Unit::Radian => None,
        },
        PmiQuantity::Angle => match unit {
            Unit::None | Unit::Degree => Some(value.to_radians()),
            Unit::Radian => Some(value),
            Unit::Millimeter | Unit::Centimeter | Unit::Meter | Unit::Inch => None,
        },
        PmiQuantity::Ratio => match unit {
            Unit::None => Some(value),
            _ => None,
        },
        PmiQuantity::Area => None,
    }
}

fn format_value(value: PmiValue) -> String {
    let suffix = match value.quantity {
        PmiQuantity::Length => " mm",
        PmiQuantity::Angle => " rad",
        PmiQuantity::Ratio => "",
        PmiQuantity::Area => " mm^2",
    };
    format!("{}{suffix}", value.value.get())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dim(kind: PmiDimensionKind, value: f64, quantity: PmiQuantity) -> WrittenDimension {
        WrittenDimension {
            kind,
            nominal: PmiValue::new(value, quantity),
        }
    }

    #[test]
    fn explicit_text_agrees_conflicts_and_fails_closed() {
        let len = dim(PmiDimensionKind::Size, 35.0, PmiQuantity::Length);
        assert_eq!(
            classify_presentation(&len, Some("35"), true, false),
            CheckOutcome::Consistent
        );
        assert_eq!(
            classify_presentation(&len, Some("35.000"), true, false),
            CheckOutcome::Consistent
        );
        assert_eq!(
            classify_presentation(&len, Some("35. mm"), true, false),
            CheckOutcome::Consistent
        );
        assert_eq!(
            classify_presentation(&len, Some("3.5 cm"), true, false),
            CheckOutcome::Consistent
        );
        assert_eq!(
            classify_presentation(&len, Some("0.035 m"), true, false),
            CheckOutcome::Consistent
        );
        assert_eq!(
            classify_presentation(&len, Some("3.5e1"), true, false),
            CheckOutcome::Consistent
        );
        assert_eq!(
            classify_presentation(&len, Some("35.125"), true, false),
            CheckOutcome::Conflict {
                text: "35.125".to_owned()
            }
        );
        let edited = dim(PmiDimensionKind::Size, 35.125, PmiQuantity::Length);
        assert_eq!(
            classify_presentation(&edited, Some("35.000"), true, false),
            CheckOutcome::Conflict {
                text: "35.000".to_owned()
            }
        );
        assert_eq!(
            classify_presentation(&edited, Some("35"), true, false),
            CheckOutcome::Conflict {
                text: "35".to_owned()
            }
        );

        let inch = dim(PmiDimensionKind::Size, 25.4, PmiQuantity::Length);
        assert_eq!(
            classify_presentation(&inch, Some("1.0 in"), true, false),
            CheckOutcome::Consistent
        );
        assert_eq!(
            classify_presentation(&inch, Some("1\""), true, false),
            CheckOutcome::Consistent
        );

        let dia = dim(PmiDimensionKind::Diameter, 8.0, PmiQuantity::Length);
        assert_eq!(
            classify_presentation(&dia, Some("Ø8.0"), true, false),
            CheckOutcome::Consistent
        );
        assert_eq!(
            classify_presentation(&dia, Some("⌀ 8.00"), true, false),
            CheckOutcome::Consistent
        );
        assert!(matches!(
            classify_presentation(&dia, Some("R8.0"), true, false),
            CheckOutcome::Unchecked { .. }
        ));

        let rad = dim(PmiDimensionKind::Radius, 5.0, PmiQuantity::Length);
        assert_eq!(
            classify_presentation(&rad, Some("R5.0"), true, false),
            CheckOutcome::Consistent
        );

        let sdia = dim(
            PmiDimensionKind::SphericalDiameter,
            8.0,
            PmiQuantity::Length,
        );
        assert_eq!(
            classify_presentation(&sdia, Some("SØ8.0"), true, false),
            CheckOutcome::Consistent
        );

        let srad = dim(PmiDimensionKind::SphericalRadius, 5.0, PmiQuantity::Length);
        assert_eq!(
            classify_presentation(&srad, Some("SR5.0"), true, false),
            CheckOutcome::Consistent
        );

        let ang = dim(
            PmiDimensionKind::AngularSize,
            std::f64::consts::FRAC_PI_2,
            PmiQuantity::Angle,
        );
        assert_eq!(
            classify_presentation(&ang, Some("90°"), true, false),
            CheckOutcome::Consistent
        );
        assert_eq!(
            classify_presentation(&ang, Some("90 deg"), true, false),
            CheckOutcome::Consistent
        );
        assert_eq!(
            classify_presentation(&ang, Some("90"), true, false),
            CheckOutcome::Consistent
        );
        assert_eq!(
            classify_presentation(&ang, Some("1.5707963267948966 rad"), true, false),
            CheckOutcome::Consistent
        );
        assert!(matches!(
            classify_presentation(&ang, Some("90 mm"), true, false),
            CheckOutcome::Unchecked { .. }
        ));
        assert_eq!(
            classify_presentation(&ang, Some("45°"), true, false),
            CheckOutcome::Conflict {
                text: "45°".to_owned()
            }
        );

        // Fail-closed cases
        for ambiguous in [
            "",
            "   ",
            "SEE NOTE",
            "35 ± 0.1",
            "35.0 (40.0)",
            "35,000",
            "2X Ø35.0",
            "35.0 MAX",
            "35.0\nREF",
            "35.0 deg",
            "NaN",
            "inf",
        ] {
            assert!(
                matches!(
                    classify_presentation(&len, Some(ambiguous), true, false),
                    CheckOutcome::Unchecked { .. }
                ),
                "{ambiguous:?}"
            );
        }

        // Stroke-only / dropped text / missing nominal / negated
        assert!(matches!(
            classify_presentation(&len, None, false, false),
            CheckOutcome::Unchecked { .. }
        ));
        assert!(matches!(
            classify_presentation(&len, Some("35.000"), false, false),
            CheckOutcome::Unchecked { .. }
        ));
        assert_eq!(
            classify_presentation(&edited, Some("35.000"), false, false),
            CheckOutcome::Conflict {
                text: "35.000".to_owned()
            }
        );
        assert!(matches!(
            classify_presentation(&len, Some("35.000"), true, true),
            CheckOutcome::Unchecked { .. }
        ));
        let no_nom = WrittenDimension {
            kind: PmiDimensionKind::Size,
            nominal: None,
        };
        assert!(matches!(
            classify_presentation(&no_nom, None, false, false),
            CheckOutcome::Unchecked { .. }
        ));
        assert!(matches!(
            classify_presentation(&no_nom, Some("35.000"), true, false),
            CheckOutcome::Unchecked { .. }
        ));
    }
}
