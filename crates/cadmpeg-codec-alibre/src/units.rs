// SPDX-License-Identifier: Apache-2.0
//! The display units of the document and the literal of a parameter that
//! states no equation (`alibre.md` §4.8).

use cadmpeg_ir::design::expr::{Expression, Neutral, Node, UnaryOp};
use cadmpeg_ir::design::units::{Unit, UnitFactor, UnitSymbol, UnitSystem};
use cadmpeg_ir::scalar::NonNegativeReal;

use crate::history::ParameterKind;
use crate::part21::{Part21, Value};

/// How far a stored scale may differ from the factor of a unit, relative to
/// the factor: the stream writes 15 significant digits.
const SCALE_TOLERANCE: f64 = 1e-12;

/// The units in which the document displays a length and an angle.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct DisplayUnits {
    pub(crate) length: Option<UnitSymbol>,
    pub(crate) angle: Option<UnitSymbol>,
}

impl DisplayUnits {
    /// The authoring units of the definition. `None` where the stream states
    /// no length unit.
    pub(crate) fn system(self) -> Option<UnitSystem> {
        Some(UnitSystem {
            length: self.length?,
            angle: self.angle,
            mass: None,
            time: None,
        })
    }
}

/// The unit whose suffix and scale the single segment of the format `role`
/// states. The scale is the unit in millimetres or radians.
fn format_unit(part: &Part21, role: &str, suffixes: &[(&str, UnitSymbol)]) -> Option<UnitSymbol> {
    let mut formats = part.instances.values().filter(|record| {
        record.name == "MEASUREMENTFORMATPAIR"
            && record.arg(0).and_then(Value::as_str) == Some(role)
    });
    let pair = formats.next()?;
    if formats.next().is_some() {
        return None;
    }
    let format = part.of(pair.arg(1)?.as_ref()?, "MEASUREMENTFORMAT")?;
    let segments = format.arg(0)?.refs()?;
    let [segment] = segments.as_slice() else {
        return None;
    };
    let segment = part.of(*segment, "MEASUREMENTSEGMENTFORMAT")?;
    let suffix = segment.arg(6)?.as_str()?;
    let scale = segment.arg(10)?.as_real()?;
    suffixes
        .iter()
        .find(|(text, _)| *text == suffix)
        .map(|(_, symbol)| *symbol)
        .filter(|symbol| {
            let factor = symbol.canonical().0;
            (scale - factor).abs() <= SCALE_TOLERANCE * factor
        })
}

pub(crate) fn display_units(part: &Part21) -> DisplayUnits {
    DisplayUnits {
        length: format_unit(
            part,
            "Distance Format",
            &[("\"", UnitSymbol::In), ("mm", UnitSymbol::Mm)],
        ),
        // The stream writes the degree sign as an ISO 10303-21 escape, and
        // the reader keeps an escape as text.
        angle: format_unit(part, "Angle Format", &[(r"\X\B0", UnitSymbol::Deg)]),
    }
}

/// The literal of a value that the record stores without a text: a length or
/// an angle in the display unit, else in the stored centimetre or radian, and
/// a unitless value with no unit. The number is the shortest decimal that
/// gives the 15 significant digits of the value.
pub(crate) fn literal(
    kind: ParameterKind,
    stored: f64,
    display: DisplayUnits,
) -> Option<Expression> {
    let symbol = match kind {
        ParameterKind::Length => Some(display.length.unwrap_or(UnitSymbol::Cm)),
        ParameterKind::Angle => Some(display.angle.unwrap_or(UnitSymbol::Rad)),
        ParameterKind::Real | ParameterKind::Integer(_) => None,
    };
    let factor = symbol.map_or(1.0, |symbol| symbol.canonical().0);
    let fifteen = |value: f64| format!("{value:.14e}");
    let wanted = fifteen(stored.abs());
    let number = stored.abs() / factor;
    let shortest = (0..17)
        .filter_map(|places| format!("{number:.places$e}").parse::<f64>().ok())
        .find(|decimal| fifteen(decimal * factor) == wanted)
        .unwrap_or(number);
    let unit = match symbol {
        Some(symbol) => vec![UnitFactor {
            symbol,
            power: std::num::NonZeroI8::new(1)?,
        }],
        None => Vec::new(),
    };
    let literal = Node::Number {
        value: NonNegativeReal::new(shortest)?,
        unit: Unit(unit),
    };
    Some(Expression::Neutral(Neutral(if stored < 0.0 {
        Node::Unary {
            op: UnaryOp::Negate,
            operand: Box::new(literal),
        }
    } else {
        literal
    })))
}

#[cfg(test)]
mod tests;
