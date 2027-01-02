// SPDX-License-Identifier: Apache-2.0
//! Measures with units: the number and unit that a measure states, and the
//! factor and quantity of a unit in canonical units.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::{BTreeSet, HashSet};

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::design::units::{Quantity, UnitSymbol};

use super::geometry::{si_prefix, unit_scale_mm, unit_scale_radians};
use super::{RecordExt, ValueExt};
use crate::parse::{Exchange, PartialRecord, RawRecord, Value};

/// The `NAMED_UNIT` and `DERIVED_UNIT` subtypes that name a quantity.
const UNIT_KINDS: [(&str, Quantity); 7] = [
    ("LENGTH_UNIT", Quantity::LENGTH),
    ("MASS_UNIT", Quantity::of(0, 1, 0, 0)),
    ("PLANE_ANGLE_UNIT", Quantity::ANGLE),
    ("TIME_UNIT", Quantity::of(0, 0, 0, 1)),
    ("AREA_UNIT", Quantity::AREA),
    ("VOLUME_UNIT", Quantity::of(3, 0, 0, 0)),
    ("RATIO_UNIT", Quantity::REAL),
];

/// The factor from a unit to the canonical unit of its quantity.
type Scale = (f64, Quantity);

/// The number and the unit of a measure: its own attributes after the item
/// name, or those of its `MEASURE_WITH_UNIT` partial.
pub(super) fn value_and_unit(record: &RawRecord) -> Option<(f64, u64)> {
    let stated = |partial: &PartialRecord, first: usize| {
        Some((
            partial.parameters.get(first)?.typed_number()?,
            partial.parameters.get(first.checked_add(1)?)?.reference()?,
        ))
    };
    record
        .partial("MEASURE_REPRESENTATION_ITEM")
        .and_then(|item| stated(item, 1))
        .or_else(|| stated(record.partial("MEASURE_WITH_UNIT")?, 0))
}

/// The scale of `unit`, or the name of the unit that has none.
pub(super) fn canonical(
    exchange: &Exchange,
    unit: u64,
    ctx: &DecodeContext<'_>,
) -> Result<Result<Scale, String>, CodecError> {
    match ctx.run_part(|| scale(exchange, unit, &mut BTreeSet::new(), ctx))? {
        Ok(result) => Ok(result),
        Err(error) => Ok(Err(format!("#{unit} ({error})"))),
    }
}

/// The factor and real-valued `[length, mass, angle, time]` exponents of a
/// derived unit.
pub(super) struct RealScale {
    pub(super) factor: f64,
    pub(super) exponents: [f64; 4],
}

/// The outcome of resolving a `DERIVED_UNIT`'s elements.
enum DerivedScale {
    None,
    Resolved(RealScale),
    Unreadable(String),
}

/// The scale and real-valued `[length, mass, angle, time]` exponents of a
/// `DERIVED_UNIT` (or unit with derived elements), allowing fractional element
/// exponents.
pub(super) fn derived_unit_scale(
    exchange: &Exchange,
    unit: u64,
    ctx: &DecodeContext<'_>,
) -> Result<Option<RealScale>, CodecError> {
    let Some(record) = exchange.records().get(unit) else {
        return Ok(None);
    };
    let Some(elements) = derived_elements(record) else {
        return Ok(None);
    };
    let mut active = BTreeSet::from([unit]);
    match ctx.run_part(|| derived_scale(exchange, elements, &mut active, ctx))? {
        Ok(DerivedScale::Resolved(resolved)) => Ok(Some(resolved)),
        Ok(DerivedScale::None | DerivedScale::Unreadable(_)) | Err(_) => Ok(None),
    }
}

fn scale(
    exchange: &Exchange,
    unit: u64,
    active: &mut BTreeSet<u64>,
    ctx: &DecodeContext<'_>,
) -> Result<Result<Scale, String>, CodecError> {
    let _depth = ctx.enter_nested("step_unit_scale_walk")?;
    let Some(record) = exchange.records().get(unit) else {
        return Ok(Err(format!("#{unit}")));
    };
    if let Some(millimetres) = unit_scale_mm(unit, exchange, &mut BTreeSet::new(), ctx)? {
        return Ok(Ok((millimetres.get(), Quantity::LENGTH)));
    }
    if let Some(radians) = unit_scale_radians(unit, exchange, &mut BTreeSet::new(), ctx)? {
        return Ok(Ok((radians.get(), Quantity::ANGLE)));
    }
    if !active.insert(unit) {
        return Ok(Err(unit_name(exchange, unit, record)));
    }
    let scale = if let Some(si) = record.partial("SI_UNIT") {
        si_scale(si)
    } else if let Some((factor, base)) = conversion_factor(exchange, record) {
        match scale(exchange, base, active, ctx)? {
            Ok((scale, quantity)) => Some((factor * scale, quantity)),
            Err(name) => return Ok(Err(name)),
        }
    } else if let Some(elements) = derived_elements(record) {
        match derived_scale(exchange, elements, active, ctx)? {
            DerivedScale::Unreadable(name) => return Ok(Err(name)),
            DerivedScale::None => None,
            DerivedScale::Resolved(RealScale { factor, exponents }) => {
                let [length, mass, angle, time] = exponents;
                match (
                    exact_i8(length),
                    exact_i8(mass),
                    exact_i8(angle),
                    exact_i8(time),
                ) {
                    (Some(l), Some(m), Some(a), Some(t)) => {
                        Some((factor, Quantity::of(l, m, a, t)))
                    }
                    _ => None,
                }
            }
        }
    } else {
        record.partial("RATIO_UNIT").map(|_| (1.0, Quantity::REAL))
    };
    active.remove(&unit);
    let scale = scale.filter(|(factor, quantity)| {
        factor.is_finite()
            && *factor > 0.0
            && UNIT_KINDS
                .iter()
                .all(|(kind, of)| of == quantity || record.partial(kind).is_none())
    });
    Ok(scale.ok_or_else(|| unit_name(exchange, unit, record)))
}

fn si_scale(unit: &PartialRecord) -> Option<Scale> {
    let prefix = match unit.parameters.first()? {
        Value::Omitted => 1.0,
        Value::Enumeration(prefix) => si_prefix(prefix)?,
        _ => return None,
    };
    let (metre, _) = UnitSymbol::M.canonical();
    let (factor, quantity) = match unit.parameters.get(1)?.enumeration()? {
        "GRAM" => UnitSymbol::G.canonical(),
        "SECOND" => UnitSymbol::S.canonical(),
        "HERTZ" => (1.0, Quantity::of(0, 0, 0, -1)),
        "NEWTON" => (metre, Quantity::of(1, 1, 0, -2)),
        "PASCAL" => (1.0 / metre, Quantity::of(-1, 1, 0, -2)),
        "JOULE" => (metre * metre, Quantity::of(2, 1, 0, -2)),
        "WATT" => (metre * metre, Quantity::of(2, 1, 0, -3)),
        _ => return None,
    };
    Some((prefix * factor, quantity))
}

/// The scale and real-valued `[length, mass, angle, time]` dimension of the
/// product of `elements`.
fn derived_scale(
    exchange: &Exchange,
    elements: &[Value],
    active: &mut BTreeSet<u64>,
    ctx: &DecodeContext<'_>,
) -> Result<DerivedScale, CodecError> {
    let (mut over, mut under) = (1.0, 1.0);
    let mut exponents = [0.0f64; 4];
    ctx.charge_entities(
        cadmpeg_core::decode::u64_from_index(elements.len()),
        "STEP derived unit elements",
    )?;
    for element in elements {
        let Some((base, exponent)) = derived_element(exchange, element) else {
            return Ok(DerivedScale::None);
        };
        let (factor, quantity) = match scale(exchange, base, active, ctx)? {
            Ok(scale) => scale,
            Err(name) => return Ok(DerivedScale::Unreadable(name)),
        };
        match exact_i8(exponent) {
            Some(power) if power < 0 => {
                let Some(negated) = i32::from(power).checked_neg() else {
                    return Ok(DerivedScale::None);
                };
                under *= factor.powi(negated);
            }
            Some(power) => over *= factor.powi(i32::from(power)),
            None => over *= factor.powf(exponent),
        }
        for (slot, q) in exponents.iter_mut().zip([
            quantity.length,
            quantity.mass,
            quantity.angle,
            quantity.time,
        ]) {
            *slot += f64::from(q) * exponent;
        }
    }
    let factor = over / under;
    Ok(if factor.is_finite() && factor > 0.0 {
        DerivedScale::Resolved(RealScale { factor, exponents })
    } else {
        DerivedScale::None
    })
}

fn exact_i8(value: f64) -> Option<i8> {
    cadmpeg_core::convert::truncate_f64_to_i64(value)
        .filter(|_| value.fract() == 0.0)
        .and_then(|power| i8::try_from(power).ok())
}

fn derived_elements(record: &RawRecord) -> Option<&[Value]> {
    record
        .partials
        .iter()
        .find_map(|partial| partial.parameters.first()?.list())
        .filter(|elements| !elements.is_empty())
}

fn derived_element(exchange: &Exchange, element: &Value) -> Option<(u64, f64)> {
    let element = exchange.records().get(element.reference()?)?;
    let element = element.partial("DERIVED_UNIT_ELEMENT")?;
    let exponent = element.parameters.get(1)?.number()?;
    exponent
        .is_finite()
        .then(|| Some((element.parameters.first()?.reference()?, exponent)))
        .flatten()
}

pub(super) fn conversion_factor(exchange: &Exchange, record: &RawRecord) -> Option<(f64, u64)> {
    let factor = exchange.records().get(conversion_record(record)?)?;
    let parameters = || {
        factor
            .partials
            .iter()
            .flat_map(|partial| &partial.parameters)
    };
    Some((
        parameters().find_map(ValueExt::typed_number)?,
        parameters().find_map(ValueExt::reference)?,
    ))
}

pub(super) fn conversion_record(record: &RawRecord) -> Option<u64> {
    record
        .partial("CONVERSION_BASED_UNIT")?
        .parameters
        .get(1)?
        .reference()
}

fn unit_name(exchange: &Exchange, unit: u64, record: &RawRecord) -> String {
    let text = ["CONVERSION_BASED_UNIT", "CONTEXT_DEPENDENT_UNIT"]
        .iter()
        .find_map(|name| record.partial(name)?.parameters.first())
        .and_then(|name| match name {
            Value::String(bytes) => exchange.decode_string(bytes).ok(),
            _ => None,
        })
        .filter(|name| !name.trim().is_empty());
    if let Some(text) = text {
        return format!("'{text}' (#{unit})");
    }
    let words = record
        .partial("SI_UNIT")
        .into_iter()
        .flat_map(|si| &si.parameters)
        .filter_map(ValueExt::enumeration)
        .collect::<Vec<_>>();
    if words.is_empty() {
        format!("{} #{unit}", record.partials.first().name)
    } else {
        format!("{} (#{unit})", words.join(" "))
    }
}

/// Claim `unit` and the records that give its scale.
pub(super) fn claim_unit(
    exchange: &Exchange,
    unit: u64,
    claims: &mut HashSet<u64>,
    ctx: &DecodeContext<'_>,
) -> Result<(), CodecError> {
    match ctx.run_part(|| claim_unit_walk(exchange, unit, claims, ctx))? {
        Ok(()) | Err(_) => Ok(()),
    }
}

fn claim_unit_walk(
    exchange: &Exchange,
    unit: u64,
    claims: &mut HashSet<u64>,
    ctx: &DecodeContext<'_>,
) -> Result<(), CodecError> {
    let _depth = ctx.enter_nested("step_unit_claim_walk")?;
    if !claims.insert(unit) {
        return Ok(());
    }
    let Some(record) = exchange.records().get(unit) else {
        return Ok(());
    };
    claims.extend(
        record
            .partial("NAMED_UNIT")
            .and_then(|partial| partial.parameters.first())
            .and_then(ValueExt::reference),
    );
    if let Some((_, base)) = conversion_factor(exchange, record) {
        claims.extend(conversion_record(record));
        return claim_unit_walk(exchange, base, claims, ctx);
    }
    for element in derived_elements(record).into_iter().flatten() {
        if let Some((base, _)) = derived_element(exchange, element) {
            claims.extend(element.reference());
            claim_unit_walk(exchange, base, claims, ctx)?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{canonical, claim_unit};
    use crate::parse::parse;
    use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};
    use std::collections::HashSet;

    #[test]
    fn unit_walks_recover_part_scoped_recursion_limit() {
        let step = b"ISO-10303-21;\nHEADER;\nFILE_SCHEMA(('AP242_MANAGED_MODEL_BASED_3D_ENGINEERING_MIM_LF'));\nENDSEC;\nDATA;\n#1=(LENGTH_UNIT()NAMED_UNIT(*)SI_UNIT(.MILLI.,.METRE.));\nENDSEC;\nEND-ISO-10303-21;\n";
        let arena = DecodeArena::new();
        let (parse_ctx, _) =
            DecodeContext::from_root_bytes(step, &arena, &DecodePolicy::service()).unwrap();
        let (exchange, _) = parse(step, &parse_ctx).unwrap();

        let mut policy = DecodePolicy::service();
        policy.limits.max_recursion_depth = 0;
        let (ctx, _) = DecodeContext::from_root_bytes(step, &arena, &policy).unwrap();
        assert!(canonical(&exchange, 1, &ctx).unwrap().is_err());
        assert!(ctx.resource_refusal().is_none());

        let mut claims = HashSet::new();
        claim_unit(&exchange, 1, &mut claims, &ctx).unwrap();
        assert!(ctx.resource_refusal().is_none());
    }
}
