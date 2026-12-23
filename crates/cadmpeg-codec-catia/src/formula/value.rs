// SPDX-License-Identifier: Apache-2.0
//! Value types of named parameters, and the literals of their stored values.

use std::num::NonZeroI8;

use cadmpeg_ir::design::dimension::ParameterRef;
use cadmpeg_ir::design::edit::{evaluate, kind_value};
use cadmpeg_ir::design::expr::{Node, UnaryOp};
use cadmpeg_ir::design::parameter::ParameterValue;
use cadmpeg_ir::design::units::{Quantity, Unit, UnitFactor, UnitSymbol, ValueKind};
use cadmpeg_ir::scalar::NonNegativeReal;

use crate::native::named_value::StoredValue;

/// The type of a named value.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum ValueType {
    Length,
    Angle,
    Real,
    Area,
    Volume,
    Mass,
    Density,
    Integer,
    Boolean,
    Text,
}

impl ValueType {
    /// The type that a record class or a relation signature names.
    pub(super) fn of_name(name: &str) -> Option<Self> {
        Some(match name {
            "LENGTH" => Self::Length,
            "ANGLE" => Self::Angle,
            "Real" | "R" => Self::Real,
            "AREA" => Self::Area,
            "VOLUME" => Self::Volume,
            "MASS" => Self::Mass,
            "DENSITY" => Self::Density,
            "Integer" | "I" => Self::Integer,
            "Boolean" => Self::Boolean,
            "String" => Self::Text,
            _ => return None,
        })
    }

    /// Whether the unit of the stored number is an assumption (open item
    /// DI-4565C).
    pub(super) const fn assumes_unit(self) -> bool {
        matches!(self, Self::Area | Self::Volume | Self::Mass | Self::Density)
    }

    /// Whether the value type names a numeric physical or dimensionless quantity.
    pub(super) const fn is_quantity(self) -> bool {
        !matches!(self, Self::Integer | Self::Boolean | Self::Text)
    }

    pub(super) const fn kind(self) -> ValueKind {
        ValueKind::Quantity(match self {
            Self::Length => Quantity::LENGTH,
            Self::Angle => Quantity::ANGLE,
            Self::Real => Quantity::REAL,
            Self::Area => Quantity::AREA,
            Self::Volume => Quantity::of(3, 0, 0, 0),
            Self::Mass => Quantity::of(0, 1, 0, 0),
            Self::Density => Quantity::of(-3, 1, 0, 0),
            Self::Integer => return ValueKind::Integer,
            Self::Boolean => return ValueKind::Boolean,
            Self::Text => return ValueKind::Text,
        })
    }

    /// The unit in which a record stores a number of this type.
    const fn stored_unit(self) -> &'static [(UnitSymbol, i8)] {
        match self {
            Self::Length => &[(UnitSymbol::Mm, 1)],
            Self::Angle => &[(UnitSymbol::Deg, 1)],
            Self::Area => &[(UnitSymbol::M, 2)],
            Self::Volume => &[(UnitSymbol::M, 3)],
            Self::Mass => &[(UnitSymbol::Kg, 1)],
            Self::Density => &[(UnitSymbol::Kg, 1), (UnitSymbol::M, -3)],
            Self::Real | Self::Integer | Self::Boolean | Self::Text => &[],
        }
    }

    /// The literal of `stored` in its stored unit, and its canonical value.
    /// `None` where the type cannot hold the stored form.
    pub(super) fn literal(
        self,
        stored: StoredValue<'_>,
    ) -> Option<(Node<ParameterRef>, ParameterValue)> {
        let node = match (self, stored) {
            (Self::Boolean, StoredValue::Boolean(value)) => Node::Boolean(value),
            (Self::Text, StoredValue::Text(value)) => Node::Text(value.to_owned()),
            (Self::Boolean | Self::Text, _) => return None,
            (_, StoredValue::Real(value)) => signed(value, unit(self.stored_unit()))?,
            (_, StoredValue::Integer(value)) => signed(f64::from(value), unit(self.stored_unit()))?,
            _ => return None,
        };
        let value = evaluate(&node, &mut |_| None).ok()?;
        let value = kind_value(&self.kind(), value).ok()?;
        Some((node, value))
    }
}

pub(super) fn unit(factors: &[(UnitSymbol, i8)]) -> Unit {
    Unit(
        factors
            .iter()
            .filter_map(|&(symbol, power)| {
                NonZeroI8::new(power).map(|power| UnitFactor { symbol, power })
            })
            .collect(),
    )
}

fn signed(value: f64, unit: Unit) -> Option<Node<ParameterRef>> {
    let node = Node::Number {
        value: NonNegativeReal::new(value.abs())?,
        unit,
    };
    Some(if value < 0.0 {
        Node::Unary {
            op: UnaryOp::Negate,
            operand: Box::new(node),
        }
    } else {
        node
    })
}

#[cfg(test)]
mod tests;
