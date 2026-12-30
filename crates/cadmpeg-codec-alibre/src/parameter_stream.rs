// SPDX-License-Identifier: Apache-2.0
//! The `DESIGN_PARAMETER_DATA` stream: a second copy of the names, unit codes,
//! and values of the part parameters (`alibre.md` §4.4.2).
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use cadmpeg_core::decode::View;
use cadmpeg_ir::design::parameter::{DesignParameter, ParameterValue};
use cadmpeg_ir::design::units::{Quantity, ValueKind};

use crate::units::CM_TO_MM;

const VALUE_TOLERANCE: f64 = 1e-12;

#[derive(Debug, Clone, Copy, PartialEq)]
enum Stored {
    Length(f64),
    Angle(f64),
    Real(f64),
    Integer(i64),
}

#[derive(Debug, Clone, PartialEq)]
struct Entry<'a> {
    name: &'a str,
    value: Stored,
}

fn parse(mut stream: View<'_>) -> Option<Vec<Entry<'_>>> {
    let count = stream.u32_le()?;
    let count = stream.counted(u64::from(count), 6)?.get();
    let mut heads = Vec::new();
    for _ in 0..count {
        if stream.u8()? != 0 {
            return None;
        }
        let length = usize::from(stream.u8()?);
        let name = std::str::from_utf8(stream.take(length)?).ok()?;
        heads.push((name, stream.u32_le()?));
    }
    if stream.u32_le()? != 1 || stream.u32_le()? != 0 {
        return None;
    }
    let mut entries = Vec::new();
    for (name, unit) in heads {
        let value = match unit {
            0 => Stored::Length(stream.f64_le()? * CM_TO_MM),
            1 => Stored::Angle(stream.f64_le()?),
            2 => Stored::Integer(i64::from(stream.i32_le()?)),
            3 => Stored::Real(stream.f64_le()?),
            _ => return None,
        };
        entries.push(Entry { name, value });
    }
    (stream.remaining() == 0).then_some(entries)
}

fn holds(parameter: &DesignParameter, stored: Stored) -> bool {
    let (kind, number) = match stored {
        Stored::Length(number) => (ValueKind::Quantity(Quantity::LENGTH), number),
        Stored::Angle(number) => (ValueKind::Quantity(Quantity::ANGLE), number),
        Stored::Real(number) => (ValueKind::Quantity(Quantity::REAL), number),
        Stored::Integer(number) => {
            return parameter.kind == Some(ValueKind::Integer)
                && parameter.value == Some(ParameterValue::Integer(number));
        }
    };
    let Some(ParameterValue::Number(value)) = &parameter.value else {
        return false;
    };
    let value = value.get();
    parameter.kind == Some(kind)
        && number.is_finite()
        && value.is_finite()
        && (value - number).abs() <= VALUE_TOLERANCE * value.abs().max(number.abs())
}

pub(crate) fn is_carried(stream: View<'_>, parameters: &[DesignParameter]) -> bool {
    let Some(entries) = parse(stream) else {
        return false;
    };
    let mut named = std::collections::BTreeMap::new();
    for parameter in parameters {
        if let Some(name) = &parameter.name {
            cadmpeg_core::decode::insert_unique(
                &mut named,
                name.as_str().to_ascii_uppercase(),
                parameter,
            );
        }
    }
    entries.iter().all(|entry| {
        named
            .remove(&entry.name.to_ascii_uppercase())
            .flatten()
            .is_some_and(|parameter| holds(parameter, entry.value))
    })
}

#[cfg(test)]
mod tests;
