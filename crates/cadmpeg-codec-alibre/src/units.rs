// SPDX-License-Identifier: Apache-2.0
//! The centimetre model unit, the quantity of a parameter, the display units
//! of the document, and the literal of a parameter that states no equation
//! (`alibre.md` §4.8).
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use cadmpeg_ir::design::expr::{Expression, Neutral, Node};
use cadmpeg_ir::design::units::{Unit, UnitSymbol, UnitSystem};

use crate::part21::{Part21, Value};

pub(crate) const CM_TO_MM: f64 = cadmpeg_ir::design::units::UnitSymbol::Cm.canonical().0;

const SCALE_TOLERANCE: f64 = 1e-12;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ParameterKind {
    Length,
    Angle,
    Real,
    Integer(i64),
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct DisplayUnits {
    pub(crate) length: Option<UnitSymbol>,
    pub(crate) angle: Option<UnitSymbol>,
}

impl DisplayUnits {
    pub(crate) fn system(self) -> Option<UnitSystem> {
        Some(UnitSystem {
            angle: self.angle,
            ..UnitSystem::new(self.length?)
        })
    }
}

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
        angle: format_unit(part, "Angle Format", &[("\u{b0}", UnitSymbol::Deg)]),
    }
}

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
    let unit = symbol.map(Unit::from).unwrap_or_default();
    Node::stored(stored, unit).map(|literal| Expression::Neutral(Neutral(literal)))
}

#[cfg(test)]
mod tests;
