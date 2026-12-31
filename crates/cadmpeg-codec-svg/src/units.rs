// SPDX-License-Identifier: Apache-2.0
//! W3C SVG physical length units, `viewBox`, and `preserveAspectRatio` parsing.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

/// Millimeters per international inch.
pub(crate) const MM_PER_INCH: f64 = cadmpeg_ir::design::units::UnitSymbol::In.canonical().0;
/// W3C CSS reference pixels per inch (96 DPI).
pub(crate) const CSS_DPI: f64 = 96.0;
/// Millimeters per CSS pixel (`25.4 / 96.0`).
pub(crate) const MM_PER_PX: f64 = MM_PER_INCH / CSS_DPI;
/// Millimeters per typographic point (`25.4 / 72.0`).
pub(crate) const MM_PER_PT: f64 = MM_PER_INCH / 72.0;
/// Millimeters per typographic pica (`25.4 / 6.0`).
pub(crate) const MM_PER_PC: f64 = MM_PER_INCH / 6.0;
/// Millimeters per centimeter.
pub(crate) const MM_PER_CM: f64 = cadmpeg_ir::design::units::UnitSymbol::Cm.canonical().0;
/// Millimeters per CSS quarter-millimeter (`Q`).
pub(crate) const MM_PER_Q: f64 = 0.25;

/// Recognized W3C SVG / CSS length unit suffixes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum LengthUnit {
    User,
    Px,
    Mm,
    Cm,
    In,
    Pt,
    Pc,
    Q,
    Percent,
    Unsupported,
}

impl LengthUnit {
    /// Millimeters per unit for absolute physical units and user/pixel units.
    pub(crate) const fn mm_factor(self) -> Option<f64> {
        match self {
            Self::User | Self::Px => Some(MM_PER_PX),
            Self::Mm => Some(1.0),
            Self::Cm => Some(MM_PER_CM),
            Self::In => Some(MM_PER_INCH),
            Self::Pt => Some(MM_PER_PT),
            Self::Pc => Some(MM_PER_PC),
            Self::Q => Some(MM_PER_Q),
            Self::Percent | Self::Unsupported => None,
        }
    }

    /// User units (CSS pixels at 96 DPI) per unit for absolute units.
    pub(crate) const fn user_units_factor(self) -> Option<f64> {
        match self {
            Self::User | Self::Px => Some(1.0),
            Self::Mm => Some(CSS_DPI / MM_PER_INCH),
            Self::Cm => Some(CSS_DPI * MM_PER_CM / MM_PER_INCH),
            Self::In => Some(CSS_DPI),
            Self::Pt => Some(CSS_DPI / 72.0),
            Self::Pc => Some(CSS_DPI / 6.0),
            Self::Q => Some(CSS_DPI * MM_PER_Q / MM_PER_INCH),
            Self::Percent | Self::Unsupported => None,
        }
    }

    /// Whether this unit names a real physical length rather than `px`/unitless.
    pub(crate) const fn is_physical(self) -> bool {
        matches!(
            self,
            Self::Mm | Self::Cm | Self::In | Self::Pt | Self::Pc | Self::Q
        )
    }

    pub(crate) const fn label(self) -> &'static str {
        match self {
            Self::User => "user",
            Self::Px => "px",
            Self::Mm => "mm",
            Self::Cm => "cm",
            Self::In => "in",
            Self::Pt => "pt",
            Self::Pc => "pc",
            Self::Q => "q",
            Self::Percent => "%",
            Self::Unsupported => "relative",
        }
    }
}

/// Parsed SVG length attribute value and unit.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct LengthValue {
    pub(crate) value: f64,
    pub(crate) unit: LengthUnit,
}

impl LengthValue {
    /// Converts an absolute length to millimeters.
    pub(crate) fn to_mm(self) -> Option<f64> {
        let factor = self.unit.mm_factor()?;
        let mm = self.value * factor;
        mm.is_finite().then_some(mm)
    }

    /// Converts this length into local user units, resolving `%` against
    /// `percent_basis` when available.
    pub(crate) fn to_user_units(
        self,
        percent_basis: Option<f64>,
    ) -> Result<f64, LengthResolveError> {
        match self.unit {
            LengthUnit::Percent => {
                let basis = percent_basis.ok_or(LengthResolveError::UnresolvedUnit)?;
                let resolved = self.value * basis / 100.0;
                if resolved.is_finite() {
                    Ok(resolved)
                } else {
                    Err(LengthResolveError::NonFinite)
                }
            }
            LengthUnit::Unsupported => Err(LengthResolveError::UnresolvedUnit),
            unit => {
                let factor = unit
                    .user_units_factor()
                    .ok_or(LengthResolveError::UnresolvedUnit)?;
                let resolved = self.value * factor;
                if resolved.is_finite() {
                    Ok(resolved)
                } else {
                    Err(LengthResolveError::NonFinite)
                }
            }
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum LengthResolveError {
    UnresolvedUnit,
    NonFinite,
}

/// Parses an SVG length attribute (`[+-]?digits[.digits][eE[+-]?digits][unit]`).
pub(crate) fn parse_length(raw: &str) -> Option<LengthValue> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    let (num_str, rest) = split_number_prefix(trimmed)?;
    let value: f64 = num_str.parse().ok()?;
    if !value.is_finite() {
        return None;
    }
    let suffix = rest.trim();
    let unit = if suffix.is_empty() {
        LengthUnit::User
    } else if suffix.eq_ignore_ascii_case("px") {
        LengthUnit::Px
    } else if suffix.eq_ignore_ascii_case("mm") {
        LengthUnit::Mm
    } else if suffix.eq_ignore_ascii_case("cm") {
        LengthUnit::Cm
    } else if suffix.eq_ignore_ascii_case("in") {
        LengthUnit::In
    } else if suffix.eq_ignore_ascii_case("pt") {
        LengthUnit::Pt
    } else if suffix.eq_ignore_ascii_case("pc") {
        LengthUnit::Pc
    } else if suffix.eq_ignore_ascii_case("q") {
        LengthUnit::Q
    } else if suffix == "%" {
        LengthUnit::Percent
    } else if suffix.eq_ignore_ascii_case("em")
        || suffix.eq_ignore_ascii_case("ex")
        || suffix.eq_ignore_ascii_case("rem")
        || suffix.eq_ignore_ascii_case("ch")
        || suffix.eq_ignore_ascii_case("vw")
        || suffix.eq_ignore_ascii_case("vh")
        || suffix.eq_ignore_ascii_case("vmin")
        || suffix.eq_ignore_ascii_case("vmax")
    {
        LengthUnit::Unsupported
    } else {
        return None;
    };
    Some(LengthValue { value, unit })
}

/// Splits a W3C CSS/SVG numeric literal prefix from the remaining string.
pub(crate) fn split_number_prefix(input: &str) -> Option<(&str, &str)> {
    let bytes = input.as_bytes();
    let mut idx = 0;
    if matches!(bytes.get(idx), Some(b'+' | b'-')) {
        idx = idx.checked_add(1)?;
    }
    let digits_start = idx;
    while matches!(bytes.get(idx), Some(b'0'..=b'9')) {
        idx = idx.checked_add(1)?;
    }
    let has_int_digits = idx > digits_start;
    let mut has_frac_digits = false;
    if bytes.get(idx) == Some(&b'.') {
        idx = idx.checked_add(1)?;
        let frac_start = idx;
        while matches!(bytes.get(idx), Some(b'0'..=b'9')) {
            idx = idx.checked_add(1)?;
        }
        has_frac_digits = idx > frac_start;
    }
    if !has_int_digits && !has_frac_digits {
        return None;
    }
    if matches!(bytes.get(idx), Some(b'e' | b'E')) {
        let exp_start = idx;
        let mut probe = idx.checked_add(1)?;
        if matches!(bytes.get(probe), Some(b'+' | b'-')) {
            probe = probe.checked_add(1)?;
        }
        let exp_digits_start = probe;
        while matches!(bytes.get(probe), Some(b'0'..=b'9')) {
            probe = probe.checked_add(1)?;
        }
        if probe > exp_digits_start {
            idx = probe;
        } else {
            idx = exp_start;
        }
    }
    let head = input.get(..idx)?;
    let tail = input.get(idx..)?;
    Some((head, tail))
}

/// Parsed `viewBox="min-x min-y width height"`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct ViewBox {
    pub(crate) min_x: f64,
    pub(crate) min_y: f64,
    pub(crate) width: f64,
    pub(crate) height: f64,
}

/// Parses an SVG `viewBox` attribute.
pub(crate) fn parse_view_box(raw: &str) -> Option<ViewBox> {
    let mut cursor = raw.trim();
    let mut values = [0.0_f64; 4];
    for (slot_index, slot) in values.iter_mut().enumerate() {
        cursor = cursor.trim_start_matches(is_svg_whitespace);
        if slot_index > 0 {
            if let Some(after_comma) = cursor.strip_prefix(',') {
                cursor = after_comma.trim_start_matches(is_svg_whitespace);
            }
        }
        let (num_str, rest) = split_number_prefix(cursor)?;
        let val: f64 = num_str.parse().ok()?;
        if !val.is_finite() {
            return None;
        }
        *slot = val;
        cursor = rest;
    }
    if !cursor.trim_matches(is_svg_whitespace).is_empty() {
        return None;
    }
    if values[2] < 0.0 || values[3] < 0.0 {
        return None;
    }
    Some(ViewBox {
        min_x: values[0],
        min_y: values[1],
        width: values[2],
        height: values[3],
    })
}

/// Horizontal or vertical alignment component of `preserveAspectRatio`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Align {
    Min,
    Mid,
    Max,
}

impl Align {
    pub(crate) const fn factor(self) -> f64 {
        match self {
            Self::Min => 0.0,
            Self::Mid => 0.5,
            Self::Max => 1.0,
        }
    }
}

/// Parsed `preserveAspectRatio` attribute.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum PreserveAspectRatio {
    None,
    Align { x: Align, y: Align, slice: bool },
}

impl Default for PreserveAspectRatio {
    fn default() -> Self {
        Self::Align {
            x: Align::Mid,
            y: Align::Mid,
            slice: false,
        }
    }
}

/// Parses an SVG `preserveAspectRatio` attribute.
pub(crate) fn parse_preserve_aspect_ratio(raw: &str) -> Option<PreserveAspectRatio> {
    let mut tokens = raw.split(is_svg_whitespace).filter(|t| !t.is_empty());
    let mut first = tokens.next()?;
    if first == "defer" {
        first = tokens.next()?;
    }
    if first == "none" {
        if tokens.next().is_some() {
            return None;
        }
        return Some(PreserveAspectRatio::None);
    }
    let (x, y) = match first {
        "xMinYMin" => (Align::Min, Align::Min),
        "xMidYMin" => (Align::Mid, Align::Min),
        "xMaxYMin" => (Align::Max, Align::Min),
        "xMinYMid" => (Align::Min, Align::Mid),
        "xMidYMid" => (Align::Mid, Align::Mid),
        "xMaxYMid" => (Align::Max, Align::Mid),
        "xMinYMax" => (Align::Min, Align::Max),
        "xMidYMax" => (Align::Mid, Align::Max),
        "xMaxYMax" => (Align::Max, Align::Max),
        _ => return None,
    };
    let slice = match tokens.next() {
        None | Some("meet") => false,
        Some("slice") => true,
        Some(_) => return None,
    };
    if tokens.next().is_some() {
        return None;
    }
    Some(PreserveAspectRatio::Align { x, y, slice })
}

/// Current viewport dimensions in user units for `%` length resolution.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct ViewportSize {
    pub(crate) width: Option<f64>,
    pub(crate) height: Option<f64>,
}

impl ViewportSize {
    /// Diagonal percentage basis per W3C SVG 1.1 §7.10: `sqrt(w^2 + h^2) / sqrt(2)`.
    pub(crate) fn diagonal(self) -> Option<f64> {
        let w = self.width?;
        let h = self.height?;
        let d = w.hypot(h) / std::f64::consts::SQRT_2;
        d.is_finite().then_some(d)
    }
}

pub(crate) const fn is_svg_whitespace(ch: char) -> bool {
    matches!(ch, ' ' | '\t' | '\n' | '\r' | '\u{000c}')
}

#[cfg(test)]
mod tests {
    use super::{
        parse_length, parse_preserve_aspect_ratio, parse_view_box, Align, LengthUnit,
        PreserveAspectRatio, MM_PER_INCH, MM_PER_PC, MM_PER_PT, MM_PER_PX,
    };

    const EPS: f64 = 1e-12;

    #[test]
    fn converts_all_physical_svg_units_to_millimeters() {
        let cases = [
            ("10mm", 10.0, LengthUnit::Mm),
            ("2.5cm", 25.0, LengthUnit::Cm),
            ("1in", MM_PER_INCH, LengthUnit::In),
            ("72pt", 72.0 * MM_PER_PT, LengthUnit::Pt),
            ("6pc", 6.0 * MM_PER_PC, LengthUnit::Pc),
            ("96px", 96.0 * MM_PER_PX, LengthUnit::Px),
            ("96", 96.0 * MM_PER_PX, LengthUnit::User),
            ("4Q", 1.0, LengthUnit::Q),
        ];
        for (raw, expected_mm, expected_unit) in cases {
            let parsed = parse_length(raw).expect("valid length");
            assert_eq!(parsed.unit, expected_unit, "{raw}");
            let mm = parsed.to_mm().expect("mm");
            assert!(
                (mm - expected_mm).abs() < EPS,
                "{raw}: got {mm}, want {expected_mm}"
            );
        }
        assert_eq!(parse_length("50%").unwrap().unit, LengthUnit::Percent);
        assert_eq!(parse_length("2em").unwrap().unit, LengthUnit::Unsupported);
        assert!(parse_length("10foo").is_none());
        assert!(parse_length("NaN").is_none());
    }

    #[test]
    fn parses_view_box_and_preserve_aspect_ratio() {
        let vb = parse_view_box(" -10, -20 200, 100 ").expect("viewBox");
        assert_eq!(vb.min_x, -10.0);
        assert_eq!(vb.min_y, -20.0);
        assert_eq!(vb.width, 200.0);
        assert_eq!(vb.height, 100.0);
        assert!(parse_view_box("0 0 -10 10").is_none());
        assert!(parse_view_box("0 0 10").is_none());
        assert!(parse_view_box("0 0 10 10 5").is_none());

        assert_eq!(
            parse_preserve_aspect_ratio("none"),
            Some(PreserveAspectRatio::None)
        );
        assert_eq!(
            parse_preserve_aspect_ratio("defer xMinYMax slice"),
            Some(PreserveAspectRatio::Align {
                x: Align::Min,
                y: Align::Max,
                slice: true,
            })
        );
        assert!(parse_preserve_aspect_ratio("xMidYMid bogus").is_none());
    }
}
