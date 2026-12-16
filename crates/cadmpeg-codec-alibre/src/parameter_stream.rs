// SPDX-License-Identifier: Apache-2.0
//! The `DESIGN_PARAMETER_DATA` stream: a second copy of the names, unit codes,
//! and values of the part parameters (`alibre.md` §4.4.2).

use std::collections::BTreeSet;

use cadmpeg_core::decode::View;
use cadmpeg_ir::design::parameter::{DesignParameter, ParameterValue};
use cadmpeg_ir::design::units::{Quantity, ValueKind};

/// How far a stored value may differ from the value of the parameter, relative
/// to the larger magnitude: `STEP_DATA` writes 15 significant digits of the
/// double that this stream holds.
const VALUE_TOLERANCE: f64 = 1e-12;

const CM_TO_MM: f64 = 10.0;

/// The value of one entry, in millimetres, radians, or the stored unit.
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

/// The entries of a stream that holds one set of values. `None` for any other
/// layout.
fn parse(mut stream: View<'_>) -> Option<Vec<Entry<'_>>> {
    let count = stream.u32_le()?;
    // An entry is at least a zero byte, a name length, and a unit code.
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
    // A stored value that is not finite, or that overflows in the conversion
    // to millimetres, is no value that the model holds.
    parameter.kind == Some(kind)
        && number.is_finite()
        && value.is_finite()
        && (value - number).abs() <= VALUE_TOLERANCE * value.abs().max(number.abs())
}

/// Whether the stream reads and each of its entries names one parameter of
/// `parameters`, without regard to ASCII case, with its unit and value. The
/// stream then states nothing that the model does not hold.
pub(crate) fn is_carried(stream: View<'_>, parameters: &[DesignParameter]) -> bool {
    let Some(entries) = parse(stream) else {
        return false;
    };
    let mut names = BTreeSet::new();
    entries.iter().all(|entry| {
        let mut named = parameters.iter().filter(|parameter| {
            parameter
                .name
                .as_ref()
                .is_some_and(|name| name.as_str().eq_ignore_ascii_case(entry.name))
        });
        names.insert(entry.name.to_ascii_uppercase())
            && matches!(
                (named.next(), named.next()),
                (Some(parameter), None) if holds(parameter, entry.value)
            )
    })
}

#[cfg(test)]
mod tests;
