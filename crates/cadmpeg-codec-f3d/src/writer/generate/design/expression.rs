// SPDX-License-Identifier: Apache-2.0
//! Fusion parameter expression text and generated parameter caches.

use cadmpeg_ir::design::dimension::{ParameterRef, RefTarget};
use cadmpeg_ir::design::edit::{self, EvalError, Value};
use cadmpeg_ir::design::expr::{format_number, Node};
use cadmpeg_ir::design::ids::ParameterId;
use cadmpeg_ir::design::units::{Quantity, Unit, UnitSymbol};

/// The unit symbols Fusion spells as `UnitSymbol::name` does.
const FUSION_UNITS: [UnitSymbol; 7] = [
    UnitSymbol::Mm,
    UnitSymbol::Cm,
    UnitSymbol::M,
    UnitSymbol::In,
    UnitSymbol::Ft,
    UnitSymbol::Deg,
    UnitSymbol::Rad,
];

/// The Fusion unit `unit` states for a parameter of `quantity`: one factor of
/// power 1 that Fusion spells.
pub(super) fn fusion_unit(unit: &Unit, quantity: Quantity) -> Option<UnitSymbol> {
    unit.symbol()
        .filter(|symbol| FUSION_UNITS.contains(symbol) && symbol.canonical().1 == quantity)
}

/// The parameter a reference names in this document, read through no
/// occurrence path.
pub(super) fn referenced(reference: &ParameterRef) -> Option<&ParameterId> {
    match (&reference.target, &reference.through) {
        (RefTarget::Parameter(id), None) => Some(id),
        _ => None,
    }
}

/// The value of `node` in canonical units,
/// with each reference's value as `value` gives it. The value is NaN where a
/// step of the arithmetic is not finite.
pub(super) fn evaluate(
    node: &Node<ParameterRef>,
    value: &impl Fn(&ParameterId) -> Option<Value>,
) -> Option<f64> {
    match edit::evaluate(node, &mut |reference| value(referenced(reference)?)) {
        Ok(Value::Number { value, .. }) => Some(value.get()),
        Err(EvalError::Domain(_)) => Some(f64::NAN),
        _ => None,
    }
}

/// A literal of `value` canonical units of `quantity`, in `unit`.
pub(super) fn quantity_literal(value: f64, unit: Option<UnitSymbol>) -> Option<String> {
    let factor = unit.map_or(1.0, |unit| unit.canonical().0);
    let number = value / factor;
    let text = format_number(number.abs()).ok()?;
    let sign = if number < 0.0 { "-" } else { "" };
    Some(match unit {
        Some(unit) => format!("{sign}{text} {}", unit.name()),
        None => format!("{sign}{text}"),
    })
}

pub(super) fn literal(value: f64, unit: &Unit) -> Option<String> {
    if unit.0.is_empty() {
        return format_number(value).ok();
    }
    let symbol = unit.symbol()?;
    if FUSION_UNITS.contains(&symbol) {
        return Some(format!("{} {}", format_number(value).ok()?, symbol.name()));
    }
    let (scale, quantity) = symbol.canonical();
    let written = match quantity {
        Quantity::LENGTH => UnitSymbol::Mm,
        Quantity::ANGLE => UnitSymbol::Rad,
        _ => return None,
    };
    quantity_literal(value * scale, Some(written))
}
