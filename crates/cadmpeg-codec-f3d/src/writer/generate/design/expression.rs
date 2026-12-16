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
    let [factor] = unit.0.as_slice() else {
        return None;
    };
    (factor.power.get() == 1
        && FUSION_UNITS.contains(&factor.symbol)
        && factor.symbol.canonical().1 == quantity)
        .then_some(factor.symbol)
}

/// The parameter a reference names in this document, read through no
/// occurrence path.
pub(super) fn referenced(reference: &ParameterRef) -> Option<&ParameterId> {
    match (&reference.target, &reference.through) {
        (RefTarget::Parameter(id), None) => Some(id),
        _ => None,
    }
}

/// Every parameter reference of `node`, in reading order.
pub(super) fn references<'a>(node: &'a Node<ParameterRef>, out: &mut Vec<&'a ParameterRef>) {
    if let Node::Reference(reference) = node {
        out.push(reference);
    }
    node.operands().for_each(|operand| references(operand, out));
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
    match unit.0.as_slice() {
        [] => format_number(value).ok(),
        [factor] if factor.power.get() == 1 => {
            let (scale, quantity) = factor.symbol.canonical();
            if FUSION_UNITS.contains(&factor.symbol) {
                Some(format!(
                    "{} {}",
                    format_number(value).ok()?,
                    factor.symbol.name()
                ))
            } else if quantity == Quantity::LENGTH {
                quantity_literal(value * scale, Some(UnitSymbol::Mm))
            } else if quantity == Quantity::ANGLE {
                quantity_literal(value * scale, Some(UnitSymbol::Rad))
            } else {
                None
            }
        }
        _ => None,
    }
}
