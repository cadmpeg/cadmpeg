// SPDX-License-Identifier: Apache-2.0
//! Document settings: the typed property sets of `PSMcluster0` and the
//! document unit system they select (`docs/formats/solidedge.md` §2).
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::BTreeSet;

use cadmpeg_core::decode::{DecodeContext, View};
use cadmpeg_core::CodecError;
use cadmpeg_ir::attributes::{AttributeTarget, AttributeValue, SourceAttribute};
use cadmpeg_ir::design::units::{UnitSymbol, UnitSystem};
use cadmpeg_ir::ids::{AttributeId, ProductDefinitionId};
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::CadIr;

use crate::layout::property_set_header as header;
use crate::loss::SolidEdgeLossCode;

pub(crate) const CLUSTER_STREAM: &str = "PSMcluster0";

const MIN_RECORD_LEN: usize = 24;
// resource-cap: MAX_NAME_BYTES = 1
const MAX_NAME_BYTES: usize = 512;
// resource-cap: MAX_STRING_BYTES = 1
const MAX_STRING_BYTES: usize = 4096;

const LENGTH_PROPERTY: &str = "DefaultDistancePrimary";
const ANGLE_PROPERTY: &str = "DefaultAnglePrimary";
/// The settings that add a smaller unit to a compound display.
const COMPOUND_UNIT_PROPERTIES: [&str; 4] = [
    "DefaultDistanceSecondary",
    "DefaultDistanceTertiary",
    "DefaultAngleSecondary",
    "DefaultAngleTertiary",
];
const PRECISION_PROPERTIES: [&str; 2] = ["DefaultDistancePrecision", "DefaultAnglePrecision"];
/// The unit code that selects no unit.
const NO_UNIT_CODE: u32 = 345;
const UNITS_SET_INDEX: u32 = 2;

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Value {
    /// Types 1, 2 and 6: a little-endian `u32`.
    Word(u32),
    /// Type 4: a little-endian IEEE 754 binary64.
    Real(f64),
    /// Type 5: a length-prefixed, NUL-padded UTF-16LE string.
    Text(String),
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Property {
    pub(crate) name: String,
    pub(crate) value: Value,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct PropertySet {
    pub(crate) index: u32,
    pub(crate) properties: Vec<Property>,
}

impl PropertySet {
    fn word(&self, name: &str) -> Option<u32> {
        self.properties
            .iter()
            .find(|property| property.name == name)
            .and_then(|property| match property.value {
                Value::Word(word) => Some(word),
                Value::Real(_) | Value::Text(_) => None,
            })
    }
}

pub(crate) fn property_sets(ctx: &DecodeContext<'_>, bytes: &[u8]) -> Vec<PropertySet> {
    let mut sets = Vec::new();
    let mut at = 0;
    while let Some(found) = find(bytes, at) {
        match walk(ctx, bytes, found) {
            Some((set, end)) => {
                sets.push(set);
                at = end;
            }
            None => {
                let Some(next) = found.checked_add(1) else {
                    break;
                };
                at = next;
            }
        }
    }
    sets
}

fn find(bytes: &[u8], from: usize) -> Option<usize> {
    let [low, high] = header::TAG_VALUE.to_le_bytes();
    let opening = [0, 0, 0, 0, low, high];
    bytes
        .get(from..)?
        .windows(opening.len())
        .position(|window| window == opening)
        .and_then(|offset| from.checked_add(offset))
}

fn walk(ctx: &DecodeContext<'_>, bytes: &[u8], start: usize) -> Option<(PropertySet, usize)> {
    let index = View::u32_le_at(bytes, start.checked_add(header::INDEX)?)?;
    let count = usize::try_from(View::u32_le_at(bytes, start.checked_add(header::COUNT)?)?).ok()?;
    let mut at = start.checked_add(header::LEN)?;
    if count > bytes.len().checked_sub(at)?.checked_div(MIN_RECORD_LEN)? {
        return None;
    }
    let mut properties = Vec::new();
    for _ in 0..count {
        let (property, end) = record(ctx, bytes, at)?;
        properties.push(property);
        at = end;
    }
    Some((PropertySet { index, properties }, at))
}

fn record(ctx: &DecodeContext<'_>, bytes: &[u8], at: usize) -> Option<(Property, usize)> {
    let length = usize::try_from(View::u32_le_at(bytes, at)?).ok()?;
    if !(4..=MAX_NAME_BYTES).contains(&length) || !length.is_multiple_of(2) {
        return None;
    }
    let start = at.checked_add(4)?;
    let name = nul_padded_utf16(ctx, bytes, start, length, false, "Solid Edge property name")?;
    let fields = start.checked_add(length)?;
    let kind = View::u32_le_at(bytes, fields.checked_add(8)?)?;
    let value_at = fields.checked_add(12)?;
    let (value, width) = match kind {
        1 | 2 | 6 => (Value::Word(View::u32_le_at(bytes, value_at)?), 4_usize),
        4 => (Value::Real(View::f64_le_at(bytes, value_at)?), 8_usize),
        5 => {
            let text_bytes = usize::try_from(View::u32_le_at(bytes, value_at)?).ok()?;
            let text_at = value_at.checked_add(4)?;
            let (text, width) = if text_bytes == 0 {
                (String::new(), 4_usize)
            } else {
                if text_bytes > MAX_STRING_BYTES || !text_bytes.is_multiple_of(2) {
                    return None;
                }
                let text = nul_padded_utf16(
                    ctx,
                    bytes,
                    text_at,
                    text_bytes,
                    true,
                    "Solid Edge property string value",
                )?;
                (text, 4_usize.checked_add(text_bytes)?)
            };
            (Value::Text(text), width)
        }
        _ => return None,
    };
    Some((Property { name, value }, value_at.checked_add(width)?))
}

fn nul_padded_utf16(
    _ctx: &DecodeContext<'_>,
    bytes: &[u8],
    start: usize,
    length: usize,
    allow_empty: bool,
    _label: &'static str,
) -> Option<String> {
    let raw = bytes.get(start..start.checked_add(length)?)?;
    let units = raw.chunks_exact(2).position(|unit| unit == [0, 0])?;
    let tail = raw.get(units.checked_mul(2)?..)?;
    if tail.iter().any(|byte| *byte != 0) {
        return None;
    }
    let text = cadmpeg_core::decode::utf16le_text(raw, units, false).ok()?;
    if (!allow_empty && text.is_empty()) || text.chars().any(char::is_control) {
        return None;
    }
    Some(text)
}

/// States the display precisions of the unit settings as attributes of
/// `definition`. Charges a compound display unit that is selected, and a
/// setting that does not read or that two sets state differently.
pub(crate) fn project_display(
    ctx: &DecodeContext<'_>,
    sets: &[PropertySet],
    definition: &ProductDefinitionId,
    ir: &mut CadIr,
    losses: &mut Vec<LossNote>,
) -> Result<(), CodecError> {
    let stated = |name: &str| {
        let mut values = sets
            .iter()
            .filter(|set| set.index == UNITS_SET_INDEX)
            .flat_map(|set| &set.properties)
            .filter(|property| property.name == name)
            .map(|property| &property.value);
        let first = values.next()?;
        Some(match first {
            Value::Word(word) if values.all(|value| value == first) => Some(*word),
            _ => None,
        })
    };
    let mut omitted: Vec<_> = COMPOUND_UNIT_PROPERTIES
        .into_iter()
        .filter(|name| stated(name).is_some_and(|code| code != Some(NO_UNIT_CODE)))
        .collect();
    for (rank, name) in (0_u32..).zip(PRECISION_PROPERTIES) {
        let Some(value) = stated(name) else {
            continue;
        };
        let Some(value) = value else {
            omitted.push(name);
            continue;
        };
        ctx.charge_entities(1, "state a Solid Edge display precision")?;
        ir.model.attributes.push(SourceAttribute {
            values: vec![Some(AttributeValue::Integer(value.into()))],
            ..SourceAttribute::new(
                AttributeId::compose(
                    &cadmpeg_ir::identity_namespace!("solidedge", "model", "display-precision"),
                    rank,
                ),
                AttributeTarget::ProductDefinition(definition.clone()).into(),
                name.to_owned(),
            )
        });
    }
    if !omitted.is_empty() {
        losses.push(SolidEdgeLossCode::SettingsNotTransferred.note(format!(
            "unit settings are not transferred: {}",
            omitted.join(", ")
        )));
    }
    Ok(())
}

pub(crate) fn unit_system(sets: &[PropertySet], losses: &mut Vec<LossNote>) -> Option<UnitSystem> {
    let mut conflicts = Vec::new();
    for name in [LENGTH_PROPERTY, ANGLE_PROPERTY] {
        let mut values = sets
            .iter()
            .filter(|set| set.index == UNITS_SET_INDEX)
            .flat_map(|set| &set.properties)
            .filter(|property| property.name == name)
            .map(|property| &property.value);
        if let Some(first) = values.next() {
            if !values.all(|value| value == first) {
                conflicts.push(name);
            }
        }
    }
    if !conflicts.is_empty() {
        losses.push(SolidEdgeLossCode::SettingsNotTransferred.note(format!(
            "unit settings are not transferred: {}",
            conflicts.join(", ")
        )));
    }
    let Some(set) = sets
        .iter()
        .find(|set| set.index == UNITS_SET_INDEX && set.word(LENGTH_PROPERTY).is_some())
    else {
        losses.push(SolidEdgeLossCode::UnitsUnread.note(format!(
            "{}; the document unit system is not transferred",
            absent_length_unit(sets)
        )));
        return None;
    };
    let length = set
        .word(LENGTH_PROPERTY)
        .and_then(|code| resolve(LENGTH_PROPERTY, "length", code, length_code(code), losses))?;
    let angle = match set.word(ANGLE_PROPERTY) {
        Some(code) => resolve(ANGLE_PROPERTY, "angle", code, angle_code(code), losses),
        None => {
            losses.push(SolidEdgeLossCode::UnitsUnread.note(format!(
                "the property set storing {LENGTH_PROPERTY} stores no {ANGLE_PROPERTY}"
            )));
            None
        }
    };
    Some(UnitSystem {
        angle,
        ..UnitSystem::new(length)
    })
}

fn absent_length_unit(sets: &[PropertySet]) -> String {
    if sets.iter().any(|set| set.index == UNITS_SET_INDEX) {
        return format!(
            "the {CLUSTER_STREAM} property set with index {UNITS_SET_INDEX} stores no {LENGTH_PROPERTY} code"
        );
    }
    let others: BTreeSet<_> = sets
        .iter()
        .filter(|set| set.word(LENGTH_PROPERTY).is_some())
        .map(|set| set.index)
        .collect();
    let absent =
        format!("{CLUSTER_STREAM} has no complete property set with index {UNITS_SET_INDEX}");
    if others.is_empty() {
        return format!("{absent}, and no other complete set stores {LENGTH_PROPERTY}");
    }
    let others: Vec<_> = others.iter().map(u32::to_string).collect();
    format!(
        "{absent}; {LENGTH_PROPERTY} is stored at index {}",
        others.join(", ")
    )
}

fn resolve(
    property: &str,
    quantity: &str,
    code: u32,
    resolved: Option<Code>,
    losses: &mut Vec<LossNote>,
) -> Option<UnitSymbol> {
    match resolved {
        Some(Code::Unit(unit)) => Some(unit),
        Some(Code::NotNeutral(name)) => {
            losses.push(SolidEdgeLossCode::UnitNotNeutral.note(format!(
                "{property} code {code} selects the {name} {quantity} unit, which has no neutral symbol"
            )));
            None
        }
        None => {
            losses.push(SolidEdgeLossCode::UnitCodeUnknown.note(format!(
                "{property} code {code} names no known {quantity} unit"
            )));
            None
        }
    }
}

#[derive(Clone, Copy)]
enum Code {
    Unit(UnitSymbol),
    NotNeutral(&'static str),
}

fn length_code(code: u32) -> Option<Code> {
    Some(match code {
        59 => Code::Unit(UnitSymbol::M),
        60 => Code::Unit(UnitSymbol::Nm),
        61 => Code::Unit(UnitSymbol::Mm),
        62 => Code::Unit(UnitSymbol::Cm),
        63 => Code::Unit(UnitSymbol::Km),
        64 | 361 => Code::Unit(UnitSymbol::In),
        65 | 360 => Code::Unit(UnitSymbol::Ft),
        66 => Code::Unit(UnitSymbol::Yd),
        67 => Code::Unit(UnitSymbol::Mi),
        68 => Code::NotNeutral("tenth-inch"),
        69 => Code::NotNeutral("hundredth-inch"),
        70 => Code::NotNeutral("thousandth-inch"),
        71 => Code::NotNeutral("rod"),
        72 => Code::NotNeutral("pole"),
        74 => Code::NotNeutral("chain"),
        76 => Code::NotNeutral("furlong"),
        _ => return None,
    })
}

fn angle_code(code: u32) -> Option<Code> {
    Some(match code {
        77 => Code::Unit(UnitSymbol::Rad),
        78 | 357 => Code::Unit(UnitSymbol::Deg),
        79 | 358 => Code::Unit(UnitSymbol::Arcmin),
        80 | 359 => Code::Unit(UnitSymbol::Arcsec),
        81 => Code::Unit(UnitSymbol::Grad),
        _ => return None,
    })
}

#[cfg(test)]
mod tests;
