// SPDX-License-Identifier: Apache-2.0
//! Length, angle, vector, and parameter-literal parse/format helpers.

use crate::design_read::parameters::{DimensionDisplay, ParameterValue};
use crate::equation::{self, Mark};
use cadmpeg_ir::design::dimension::ParameterRef;
use cadmpeg_ir::design::expr::Node;
use cadmpeg_ir::design::units::{Quantity, Unit, UnitSymbol, ValueKind};
use cadmpeg_ir::math::Vector3;
use cadmpeg_ir::scalar::FinitePoint3;
use cadmpeg_ir::scalar::{Angle, FiniteReal, InteriorAngle, Length, PositiveAngle, PositiveLength};

const EPS_LITERALS_VALID_PLANE_FRAME_E9: f64 = 1.0e-9;
const EPS_LITERALS_FORMAT_F64_LITERAL_E6: f64 = 1.0e-6;

pub(crate) fn valid_plane_frame(normal: Vector3, u_axis: Vector3) -> bool {
    let normal_length = normal.norm();
    let u_length = u_axis.norm();
    normal_length.is_finite()
        && u_length.is_finite()
        && normal_length > f64::EPSILON
        && u_length > f64::EPSILON
        && normal.dot(u_axis).abs() <= EPS_LITERALS_VALID_PLANE_FRAME_E9 * normal_length * u_length
}

pub(crate) fn valid_direction(direction: Vector3) -> bool {
    direction.norm().is_finite() && direction.norm() > f64::EPSILON
}

const MM_PER_INCH: f64 = cadmpeg_ir::design::units::UnitSymbol::In.canonical().0;

/// The value of a decimal number, a fraction or a whole number and a fraction, as a dimension in
/// inches shows it: `0.5`, `25/32` or `1 1/4`.
fn mixed_number(text: &str) -> Option<f64> {
    let Some((above, below)) = text.split_once('/') else {
        return text.parse().ok();
    };
    let (whole, above) = above.trim().rsplit_once(' ').unwrap_or(("0", above));
    let [whole, above, below] =
        [whole, above, below].map(|part| part.trim().parse::<u32>().ok().map(f64::from));
    let below = below.filter(|below| *below > 0.0)?;
    Some(whole? + above? / below)
}

pub(crate) fn strip_dimension_sign(text: &str) -> Option<(DimensionDisplay, &str)> {
    text.strip_prefix(['\u{2300}', '\u{00d8}'])
        .map(|rest| (DimensionDisplay::Diameter, rest))
        .or_else(|| {
            text.strip_prefix(['R', 'r'])
                .map(|rest| (DimensionDisplay::Radius, rest))
        })
}

pub(crate) fn parse_length_mm(value: &str) -> Option<Length> {
    let value = value.trim();
    let (value, display_length) =
        strip_dimension_sign(value).map_or((value, false), |(_, value)| (value.trim(), true));
    if let Some((number, unit, factor)) = strip_unit(value) {
        let (scale, quantity) = unit.canonical();
        if quantity == Quantity::LENGTH {
            return number
                .trim()
                .parse::<f64>()
                .ok()
                .and_then(|value| Length::new(value * factor * scale));
        }
    }
    if let Some(number) = value.strip_suffix('"') {
        return mixed_number(number.trim()).and_then(|value| Length::new(value * MM_PER_INCH));
    }
    display_length
        .then(|| value.parse::<f64>().ok())
        .flatten()
        .and_then(Length::new)
}

pub(crate) fn parse_positive_length_mm(value: &str) -> Option<PositiveLength> {
    parse_length_mm(value).and_then(|value| PositiveLength::try_from(value).ok())
}

pub(crate) fn parse_positive_dimension_length_mm(text: &str) -> Option<PositiveLength> {
    parse_dimension_display_length(text).and_then(|value| PositiveLength::try_from(value).ok())
}

fn number_length_mm(number: &str) -> Option<Length> {
    parse_length_mm(number).or_else(|| number.trim().parse::<f64>().ok().and_then(Length::new))
}

pub(crate) fn format_length_mm(value: Length) -> String {
    LengthLiteral(value).to_string()
}

pub(crate) fn format_length_number(value: Length) -> String {
    finite_literal(value.get())
}

/// The angle of a dimension number that states no unit.
pub(crate) fn degrees(number: f64) -> Option<Angle> {
    Angle::new(number.to_radians())
}

pub(crate) fn parse_angle_rad(value: &str) -> Option<Angle> {
    let (number, unit, _) = strip_unit(value.trim())?;
    let number = number.trim().parse::<f64>().ok()?;
    match unit {
        UnitSymbol::Deg => degrees(number),
        UnitSymbol::Rad => Angle::new(number),
        _ => None,
    }
}

pub(crate) fn parse_positive_angle_rad(value: &str) -> Option<PositiveAngle> {
    parse_angle_rad(value).and_then(|value| PositiveAngle::try_from(value).ok())
}

pub(crate) fn parse_bounded_angle_rad(value: &str) -> Option<InteriorAngle> {
    parse_positive_angle_rad(value).and_then(|value| InteriorAngle::try_from(value).ok())
}

pub(crate) fn format_angle_rad(value: Angle) -> String {
    format!("{}rad", finite_literal(value.get()))
}

pub(crate) fn format_f64_literal(value: FiniteReal) -> String {
    finite_literal(value.get())
}

fn finite_literal(value: f64) -> String {
    FiniteLiteral(value).to_string()
}

pub(crate) struct LengthLiteral(pub(crate) Length);

impl std::fmt::Display for LengthLiteral {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(formatter, "{}mm", FiniteLiteral(self.0.get()))
    }
}

struct FiniteLiteral(f64);

impl std::fmt::Display for FiniteLiteral {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let value = self.0;
        let magnitude = value.abs();
        if magnitude != 0.0 && !(EPS_LITERALS_FORMAT_F64_LITERAL_E6..1.0e15).contains(&magnitude) {
            write!(formatter, "{value:e}")
        } else {
            write!(formatter, "{value}")
        }
    }
}

pub(crate) fn parse_point3_mm(value: &str) -> Option<FinitePoint3> {
    let [x, y, z] = parse_length_components_mm(value)?;
    Some(FinitePoint3::from_coordinates(
        x.magnitude(),
        y.magnitude(),
        z.magnitude(),
    ))
}

fn parse_length_components_mm(value: &str) -> Option<[Length; 3]> {
    let mut components = value.split(',');
    let x = parse_length_mm(components.next()?.trim())?;
    let y = parse_length_mm(components.next()?.trim())?;
    let z = parse_length_mm(components.next()?.trim())?;
    components.next().is_none().then_some([x, y, z])
}

pub(crate) fn parse_vector3(value: &str) -> Option<Vector3> {
    let mut components = value.split(',');
    let x = components.next()?.trim().parse::<f64>().ok()?;
    let y = components.next()?.trim().parse::<f64>().ok()?;
    let z = components.next()?.trim().parse::<f64>().ok()?;
    components.next().is_none().then(|| Vector3::new(x, y, z))
}

pub(crate) fn parse_parameter_literal(expression: &str) -> Option<ParameterValue> {
    if dimension_display(expression).is_some() {
        return parse_dimension_display_length(expression).map(ParameterValue::Length);
    }
    let expression = expression.trim();
    if expression.eq_ignore_ascii_case("true") {
        return Some(ParameterValue::Boolean(true));
    }
    if expression.eq_ignore_ascii_case("false") {
        return Some(ParameterValue::Boolean(false));
    }
    if let Some(value) = parse_length_mm(expression) {
        return Some(ParameterValue::Length(value));
    }
    if let Some(value) = parse_angle_rad(expression) {
        return Some(ParameterValue::Angle(value));
    }
    if let Ok(value) = expression.trim().parse::<i64>() {
        return Some(ParameterValue::Integer(value));
    }
    expression
        .trim()
        .parse::<f64>()
        .ok()
        .and_then(cadmpeg_ir::scalar::FiniteReal::new)
        .map(ParameterValue::Real)
}

pub(crate) fn dimension_display(expression: &str) -> Option<DimensionDisplay> {
    let text = DimensionText::of(expression);
    text.mark
        .filter(|_| text.tagged || number_length_mm(text.number).is_some())
}

pub(crate) fn parse_dimension_display_length(expression: &str) -> Option<Length> {
    number_length_mm(DimensionText::of(expression).number)
}

pub(crate) fn parse_dimension_display_length_in(
    expression: &str,
    unit: Option<UnitSymbol>,
) -> Option<Length> {
    let (Some(shown), Some(unit)) = (DisplayNumber::of(expression), unit) else {
        return parse_dimension_display_length(expression);
    };
    let (factor, quantity) = unit.canonical();
    (quantity == Quantity::LENGTH)
        .then(|| Length::new(shown.number * factor))
        .flatten()
}

pub(crate) struct DimensionText<'a> {
    pub(crate) mark: Option<DimensionDisplay>,
    tagged: bool,
    pub(crate) number: &'a str,
}

impl<'a> DimensionText<'a> {
    pub(crate) fn of(text: &'a str) -> Self {
        use DimensionDisplay::{Diameter, Radius};
        let text = strip_dimension_count(text.trim());
        let (mark, tagged, number) = strip_diameter_modifier(text)
            .map(|rest| (Some(Diameter), true, rest))
            .or_else(|| strip_radius_modifier(text).map(|rest| (Some(Radius), true, rest)))
            .or_else(|| strip_dimension_sign(text).map(|(mark, rest)| (Some(mark), false, rest)))
            .unwrap_or((None, false, text));
        let number = strip_dimension_comment(number.trim());
        let number = if number_length_mm(number).is_some() {
            number
        } else {
            strip_dimension_fit(number).unwrap_or(number)
        };
        Self {
            mark,
            tagged,
            number,
        }
    }
}

fn strip_dimension_comment(text: &str) -> &str {
    text.strip_suffix(')')
        .and_then(|text| text.split_once('('))
        .map_or(text, |(number, _)| number.trim_end())
}

/// Relative tolerance within which a stored value is the number of a display.
pub(crate) const EPS_STORED_DISPLAY: f64 = 1.0e-9;

#[derive(Debug, Clone, Copy)]
pub(crate) struct DisplayNumber {
    pub(crate) number: f64,
    pub(crate) rounding: f64,
}

/// Half a unit in the last place of a number shown with `places` decimal places.
pub(crate) fn half_unit(places: u32) -> Option<f64> {
    let places = i32::try_from(places).ok()?.checked_neg()?;
    Some(0.5 * 10f64.powi(places))
}

impl DisplayNumber {
    pub(crate) fn of(text: &str) -> Option<Self> {
        let body = DimensionText::of(text).number;
        let number = body
            .parse::<f64>()
            .ok()
            .filter(|number| number.is_finite())?;
        let rounding = if body.contains(['e', 'E']) {
            0.0
        } else {
            let places = body.split_once('.').map_or(0, |(_, places)| places.len());
            half_unit(u32::try_from(places).ok()?)?
        };
        Some(Self { number, rounding })
    }

    /// This display as a length the part shows at `places` decimal places
    /// (`docs/formats/sldprt.md`): the text is the value rounded to those
    /// places, with trailing zeros dropped or kept, so the value is within
    /// half a unit in the last of those places, or in the display's own last
    /// place where that is finer. `None` keeps the display's own place.
    pub(crate) fn at_places(self, places: Option<u32>) -> Self {
        let Some(places) = places else {
            return self;
        };
        let rounding = half_unit(places).unwrap_or(0.0);
        Self {
            rounding: self.rounding.min(rounding),
            ..self
        }
    }

    pub(crate) fn shows(self, value: f64) -> bool {
        (value - self.number).abs()
            <= self.rounding + EPS_STORED_DISPLAY * value.abs().max(self.number.abs())
    }
}

pub(crate) fn dimension_count(expression: &str) -> Option<(u64, &str)> {
    let digit_count = expression.bytes().take_while(u8::is_ascii_digit).count();
    let (count, rest) = expression.split_at(digit_count);
    let count = (!count.is_empty())
        .then(|| count.parse::<u64>().ok())
        .flatten()?;
    (count > 0 && rest.starts_with(['X', 'x'])).then(|| (count, rest[1..].trim_start()))
}

pub(crate) fn strip_dimension_count(expression: &str) -> &str {
    dimension_count(expression).map_or(expression, |(_, rest)| rest)
}

fn strip_dimension_fit(text: &str) -> Option<&str> {
    let position = text.trim_end_matches(|character: char| character.is_ascii_digit());
    let nominal = position.trim_end_matches(|character: char| character.is_ascii_alphabetic());
    (position.len() < text.len() && nominal.len() < position.len() && !nominal.is_empty())
        .then(|| nominal.trim_end())
}

/// Yield `(mark, token_start, parsed_decimal_and_places)` for every
/// occurrence of each requested mark in `text`.
pub(crate) fn marked_decimals<'a>(
    text: &'a str,
    marks: &'a [Mark],
    allow_sign: bool,
) -> impl Iterator<Item = (Mark, usize, Option<(cadmpeg_ir::scalar::PositiveReal, u32)>)> + 'a {
    marks.iter().copied().flat_map(move |mark| {
        mark.tokens().into_iter().flat_map(move |token| {
            let mut start = 0;
            std::iter::from_fn(move || {
                let relative = text.get(start..)?.find(token)?;
                let token_start = start.checked_add(relative)?;
                let token_end = token_start.checked_add(token.len())?;
                start = token_end;
                let literal = text.get(token_end..)?.trim_start();
                let end = literal
                    .bytes()
                    .position(|byte| {
                        !byte.is_ascii_digit()
                            && byte != b'.'
                            && (!allow_sign || !matches!(byte, b'+' | b'-'))
                    })
                    .unwrap_or(literal.len());
                let value_text = literal.get(..end).unwrap_or_default();
                let parsed = value_text.split_once('.').and_then(|(whole, fractional)| {
                    if fractional.is_empty()
                        || !fractional.bytes().all(|byte| byte.is_ascii_digit())
                        || (!allow_sign
                            && (whole.is_empty()
                                || !whole.bytes().all(|byte| byte.is_ascii_digit())))
                    {
                        return None;
                    }
                    let value =
                        cadmpeg_ir::scalar::PositiveReal::new(value_text.parse::<f64>().ok()?)?;
                    let places = u32::try_from(fractional.len()).ok()?;
                    Some((value, places))
                });
                Some((mark, token_start, parsed))
            })
        })
    })
}

pub(crate) fn strip_diameter_modifier(expression: &str) -> Option<&str> {
    Mark::Diameter.strip(expression.trim())
}

pub(crate) fn strip_radius_modifier(expression: &str) -> Option<&str> {
    Mark::Radius.strip(expression.trim())
}

pub(crate) fn conic_rho_number(expression: &str) -> Option<f64> {
    let rest = strip_radius_modifier(expression)?.trim();
    let number = rest.parse::<f64>().ok()?;
    (number.is_finite() && number > 0.0 && number < 1.0).then_some(number)
}

pub(crate) fn format_parameter_value(value: &ParameterValue) -> String {
    match value {
        ParameterValue::Length(value) => format_length_mm(*value),
        ParameterValue::Angle(value) => format_angle_rad(*value),
        ParameterValue::Real(value) => format_f64_literal(*value),
        ParameterValue::Integer(value) => value.to_string(),
        ParameterValue::Boolean(value) => value.to_string(),
        ParameterValue::String(value) => value.clone(),
    }
}

pub(crate) fn without_own_name<'a>(text: &'a str, names: &[Option<&str>]) -> &'a str {
    let trimmed = text.trim_end();
    for name in names.iter().flatten().filter(|name| !name.is_empty()) {
        let quoted = equation::quoted(name);
        let unit = LITERAL_UNITS
            .iter()
            .any(|&(unit, _, _, carried)| carried && name.eq_ignore_ascii_case(unit));
        for suffix in [quoted.as_str(), name] {
            if unit && suffix == *name {
                continue;
            }
            let Some(at) = trimmed.len().checked_sub(suffix.len()) else {
                continue;
            };
            let (Some(head), Some(tail)) = (trimmed.get(..at), trimmed.get(at..)) else {
                continue;
            };
            let head = head.trim_end();
            if tail.eq_ignore_ascii_case(suffix)
                && head.starts_with(|first: char| {
                    first.is_ascii_digit() || matches!(first, '-' | '+' | '.')
                })
                && literal(head, true).is_some()
            {
                return head;
            }
        }
    }
    text
}

const INCHES_PER_MICROINCH: f64 = 1.0e-6;

/// The unit words of a number in SOLIDWORKS text: the suffix, the unit it
/// names, and the count of that unit in one of the suffix. A suffix stands
/// before every suffix that ends it, and the first row of a unit has count 1.
/// The last column is true for a word that a number carries in the text even
/// where a dimension has that word as its name.
pub(crate) const LITERAL_UNITS: [(&str, UnitSymbol, f64, bool); 19] = [
    ("deg", UnitSymbol::Deg, 1.0, true),
    ("rad", UnitSymbol::Rad, 1.0, true),
    ("mm", UnitSymbol::Mm, 1.0, true),
    ("cm", UnitSymbol::Cm, 1.0, true),
    ("km", UnitSymbol::Km, 1.0, true),
    ("um", UnitSymbol::Um, 1.0, true),
    ("\u{b5}m", UnitSymbol::Um, 1.0, false),
    ("\u{3bc}m", UnitSymbol::Um, 1.0, false),
    ("nm", UnitSymbol::Nm, 1.0, true),
    ("uin", UnitSymbol::In, INCHES_PER_MICROINCH, false),
    ("in", UnitSymbol::In, 1.0, true),
    ("ft", UnitSymbol::Ft, 1.0, true),
    ("yd", UnitSymbol::Yd, 1.0, false),
    ("mil", UnitSymbol::In, 1.0e-3, false),
    ("mi", UnitSymbol::Mi, 1.0, false),
    ("\u{c5}", UnitSymbol::Nm, 0.1, false),
    ("A", UnitSymbol::Nm, 0.1, false),
    ("\u{00b0}", UnitSymbol::Deg, 1.0, true),
    ("m", UnitSymbol::M, 1.0, true),
];

/// `text` before its unit word, the unit, and the count of the unit in one.
pub(crate) fn strip_unit(text: &str) -> Option<(&str, UnitSymbol, f64)> {
    LITERAL_UNITS
        .iter()
        .find_map(|&(suffix, unit, factor, _)| Some((text.strip_suffix(suffix)?, unit, factor)))
}

/// A literal of one number with a unit the vocabulary names, a Boolean, or a
/// global variable's bare number, which is dimensionless: its tree, kind, and
/// canonical value.
///
/// A dimension's bare number is no literal here: it is a display in the
/// document's unit, which the root definition does not state (§5.13, §5.15).
pub(crate) fn literal(
    text: &str,
    user: bool,
) -> Option<(
    Node<ParameterRef>,
    ValueKind,
    cadmpeg_ir::design::parameter::ParameterValue,
)> {
    let text = text.trim();
    if text.eq_ignore_ascii_case("true") || text.eq_ignore_ascii_case("false") {
        let flag = text.eq_ignore_ascii_case("true");
        return Some((
            Node::Boolean(flag),
            ValueKind::Boolean,
            cadmpeg_ir::design::parameter::ParameterValue::Boolean(flag),
        ));
    }
    let (signed, unit) = if let Some(number) = text.strip_suffix('"') {
        (mixed_number(number.trim())?, Some(UnitSymbol::In))
    } else {
        let (number, unit, factor) = match strip_unit(text) {
            Some((number, unit, factor)) => (number, Some(unit), factor),
            None => (text, None, 1.0),
        };
        let number = number.trim();
        let digits = number
            .bytes()
            .all(|byte| byte.is_ascii_digit() || matches!(byte, b'.' | b'-' | b'+' | b'e' | b'E'));
        if !digits {
            return None;
        }
        (number.parse::<f64>().ok()? * factor, unit)
    };
    if !signed.is_finite() {
        return None;
    }
    let (kind, value) = match unit {
        Some(symbol) => {
            let (scale, quantity) = symbol.canonical();
            (
                ValueKind::Quantity(quantity),
                cadmpeg_ir::design::parameter::ParameterValue::Number(FiniteReal::new(
                    signed * scale,
                )?),
            )
        }
        None if user => (
            ValueKind::Quantity(Quantity::REAL),
            cadmpeg_ir::design::parameter::ParameterValue::Number(FiniteReal::new(signed)?),
        ),
        None => return None,
    };
    let unit = unit.map(Unit::from).unwrap_or_default();
    Some((Node::literal(signed, unit)?, kind, value))
}

#[cfg(test)]
mod direction_tests {
    use super::{parse_vector3, valid_direction};
    fn parse_valid_direction(value: &str) -> Option<cadmpeg_ir::scalar::NonzeroVector3> {
        parse_vector3(value)
            .filter(|value| valid_direction(*value))
            .and_then(cadmpeg_ir::scalar::NonzeroVector3::new)
    }
    use cadmpeg_ir::math::Vector3;

    #[test]
    fn parsed_direction_retains_codec_threshold_and_components() {
        assert_eq!(
            parse_valid_direction("2,0,-3").map(cadmpeg_ir::scalar::NonzeroVector3::get),
            Some(Vector3::new(2.0, 0.0, -3.0))
        );
        assert!(parse_valid_direction("0,0,0").is_none());
        assert!(parse_valid_direction("NaN,0,0").is_none());
        assert!(parse_valid_direction(&format!("{},0,0", f64::EPSILON)).is_none());
        assert!(parse_valid_direction(&format!("{},0,0", f64::EPSILON * 2.0)).is_some());
    }
}

#[cfg(test)]
mod literal_tests {
    use super::{format_length_mm, parse_length_mm, LengthLiteral};
    use cadmpeg_ir::scalar::Length;

    #[test]
    fn an_inch_mark_ends_a_decimal_a_fraction_or_a_mixed_number() {
        for (text, inches) in [
            ("0.5\"", 0.5),
            ("25/32\"", 25.0 / 32.0),
            ("1 1/4\"", 1.25),
            ("R1/8\"", 0.125),
        ] {
            assert_eq!(parse_length_mm(text), Length::new(inches * 25.4), "{text}");
        }
        for text in ["25/32", "1/0\"", "1 1/\"", "1/4\"Min Thread", "\""] {
            assert_eq!(parse_length_mm(text), None, "{text}");
        }
    }

    #[test]
    fn every_length_unit_reads_as_a_length_and_as_a_literal() {
        for (text, mm) in [
            ("2yd", 1828.8),
            ("1mi", 1_609_344.0),
            ("5mil", 0.127),
            ("5uin", 0.000_127),
            ("5\u{b5}m", 0.005),
            ("5\u{3bc}m", 0.005),
            ("5\u{c5}", 0.000_000_5),
            ("5A", 0.000_000_5),
        ] {
            let read = parse_length_mm(text).map(cadmpeg_ir::scalar::Length::get);
            assert!(
                read.is_some_and(|read| (read - mm).abs() <= mm * 1e-12),
                "{text}: {read:?}"
            );
            let literal = super::literal(text, false).and_then(|(_, _, value)| match value {
                cadmpeg_ir::design::parameter::ParameterValue::Number(number) => Some(number.get()),
                _ => None,
            });
            assert!(
                literal.is_some_and(|read| (read - mm).abs() <= mm * 1e-12),
                "{text}: {literal:?}"
            );
        }
    }

    #[test]
    fn length_literal_keeps_decimal_and_scientific_boundaries() {
        for (value, expected) in [
            (0.0, "0mm"),
            (-0.0, "-0mm"),
            (3.0, "3mm"),
            (super::EPS_LITERALS_FORMAT_F64_LITERAL_E6, "0.000001mm"),
            (super::EPS_LITERALS_FORMAT_F64_LITERAL_E6 / 10.0, "1e-7mm"),
            (1.0e15, "1e15mm"),
        ] {
            let length = Length::new(value).unwrap();
            assert_eq!(format_length_mm(length), expected);
            assert_eq!(LengthLiteral(length).to_string(), expected);
        }
    }
}

#[cfg(test)]
mod dimension_text_tests {
    #[test]
    fn an_inch_mark_literal_states_inches_and_loses_the_name_after_it() {
        for (text, inches) in [("0.5\"", 0.5), ("25/32\"", 0.78125), ("1 1/4\"", 1.25)] {
            let (_, kind, value) = super::literal(text, false).unwrap();
            assert_eq!(kind, ValueKind::Quantity(Quantity::LENGTH), "{text}");
            let ParameterValue::Number(value) = value else {
                panic!("{text}: {value:?}");
            };
            assert!((value.get() - inches * 25.4).abs() < 1.0e-12, "{text}");
            let named = format!("{text}D1");
            assert_eq!(super::without_own_name(&named, &[Some("D1")]), text);
        }
        assert!(super::literal("x\"", false).is_none());
    }

    #[test]
    fn a_dimension_named_for_a_unit_word_loses_its_name_from_the_text() {
        for (text, name, value) in [
            ("0.5A", "A", "0.5"),
            ("0.5a", "a", "0.5"),
            ("5A", "A", "5"),
            ("0.13A", "A", "0.13"),
            ("12mil", "mil", "12"),
            ("25mm", "mm", "25mm"),
        ] {
            assert_eq!(super::without_own_name(text, &[Some(name)]), value);
        }
    }

    use super::{
        dimension_display, parse_dimension_display_length, parse_dimension_display_length_in,
        DimensionText, DisplayNumber,
    };
    use crate::design_read::parameters::DimensionDisplay::{Diameter, Radius};
    use cadmpeg_ir::design::parameter::ParameterValue;
    use cadmpeg_ir::design::units::{Quantity, UnitSymbol, ValueKind};
    use cadmpeg_ir::scalar::Length;

    #[test]
    fn a_bare_display_number_states_no_unit() {
        let number = |text| DisplayNumber::of(text).map(|shown| shown.number);
        assert_eq!(number("14.39"), Some(14.39));
        assert_eq!(number("R0.25"), Some(0.25));
        assert_eq!(number("<MOD-DIAM>3.7(72t gear)"), Some(3.7));
        assert_eq!(number("&lt;MOD-DIAM&gt;12"), Some(12.0));
        assert_eq!(number("4X <MOD-DIAM>6"), Some(6.0));
        assert_eq!(number("<MOD-DIAM>10H7"), Some(10.0));
        assert_eq!(number("<MOD-DIAM>10 H7"), Some(10.0));
        assert_eq!(number("1e3"), Some(1000.0));
        assert_eq!(number("12.5mm"), None);
        assert_eq!(number("<MOD-DIAM>12.7mm"), None);
        assert_eq!(number("\"wall\" * 2"), None);
        assert_eq!(number("17/32\""), None);
    }

    #[test]
    fn a_dimension_text_states_its_mark_and_its_number_with_the_unit() {
        for (text, mark, number, length) in [
            ("4X <MOD-DIAM>10H7 (REF)", Some(Diameter), "10", Some(10.0)),
            ("<MOD-RHO>2mm", Some(Radius), "2mm", Some(2.0)),
            ("<MOD-DIAM>12.7mm H7", Some(Diameter), "12.7mm", Some(12.7)),
            ("\u{2300}5mil", Some(Diameter), "5mil", Some(0.127)),
            ("R5 (REF)", Some(Radius), "5", Some(5.0)),
            ("0.005km", None, "0.005km", Some(5000.0)),
            ("Rib", None, "ib", None),
        ] {
            assert_eq!(dimension_display(text), mark, "{text}");
            assert_eq!(DimensionText::of(text).number, number, "{text}");
            assert_eq!(
                parse_dimension_display_length(text),
                length.and_then(Length::new),
                "{text}"
            );
        }
        assert_eq!(
            parse_dimension_display_length_in("0.5", Some(UnitSymbol::In)),
            Length::new(12.7)
        );
        assert_eq!(
            parse_dimension_display_length_in("0.5", Some(UnitSymbol::Mm)),
            Length::new(0.5)
        );
        assert_eq!(
            parse_dimension_display_length_in("0.5", None),
            Length::new(0.5)
        );
        assert_eq!(
            parse_dimension_display_length_in("0.5mm", Some(UnitSymbol::In)),
            Length::new(0.5)
        );
    }
}
