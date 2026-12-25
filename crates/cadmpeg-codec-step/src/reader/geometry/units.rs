// SPDX-License-Identifier: Apache-2.0
//! STEP document and context length-unit resolution and native provenance.

use std::collections::BTreeSet;

use cadmpeg_core::decode::{u64_from_index, DecodeContext};
use cadmpeg_core::CodecError;
use cadmpeg_ir::design::units::UnitSymbol;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::PositiveReal;
use cadmpeg_ir::SourceProvenance;

use crate::loss::StepLossCode;
use crate::native::{
    StepContextLengthUnit, StepLengthUnitDecl, StepLengthUnitRecord, StepLengthUnitStatus,
};
use crate::parse::{Exchange, RawRecord, Value};

use super::super::{record_values, RecordExt, ValueExt};
use super::{si_prefix, unique_scale};

const UNRESOLVED_MESSAGE: &str =
    "the document length unit did not resolve; coordinates are unscaled and reported as millimetres";
const ASSUMED_MESSAGE: &str =
    "no length unit was declared; coordinates are unscaled and millimetre default (factor 1.0 to millimetres) was assumed";
const ASSUMED_DEFAULT_NAME: &str = "millimeter";

/// The kinds of a `NAMED_UNIT` and the exponents of length, mass, time,
/// electric current, thermodynamic temperature, amount of substance and
/// luminous intensity that ISO 10303-41 gives to each.
const UNIT_DIMENSIONS: [(&str, [f64; 7]); 12] = [
    ("LENGTH_UNIT", [1.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0]),
    ("MASS_UNIT", [0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 0.0]),
    ("TIME_UNIT", [0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0]),
    ("ELECTRIC_CURRENT_UNIT", [0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0]),
    (
        "THERMODYNAMIC_TEMPERATURE_UNIT",
        [0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0],
    ),
    (
        "AMOUNT_OF_SUBSTANCE_UNIT",
        [0.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0],
    ),
    (
        "LUMINOUS_INTENSITY_UNIT",
        [0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 1.0],
    ),
    ("PLANE_ANGLE_UNIT", [0.0; 7]),
    ("SOLID_ANGLE_UNIT", [0.0; 7]),
    ("RATIO_UNIT", [0.0; 7]),
    ("AREA_UNIT", [2.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0]),
    ("VOLUME_UNIT", [3.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0]),
];

/// The `DIMENSIONAL_EXPONENTS` records that state no more than the kind of
/// every `NAMED_UNIT` that references them.
pub(super) fn redundant_exponents(exchange: &Exchange) -> BTreeSet<u64> {
    let mut redundant = BTreeSet::new();
    let mut differing = BTreeSet::new();
    for (_, record) in exchange.entities("NAMED_UNIT") {
        let Some(id) = record
            .partial("NAMED_UNIT")
            .and_then(|unit| unit.parameters.first())
            .and_then(ValueExt::reference)
        else {
            continue;
        };
        let stated = exchange
            .records()
            .get(id)
            .filter(|exponents| exponents.simple_name() == Some("DIMENSIONAL_EXPONENTS"))
            .and_then(|exponents| {
                exponents
                    .parameters()
                    .iter()
                    .map(ValueExt::number)
                    .collect::<Option<Vec<_>>>()
            });
        let Some(stated) = stated else {
            continue;
        };
        let mut kinds = UNIT_DIMENSIONS
            .iter()
            .filter(|(kind, _)| record.partial(kind).is_some())
            .peekable();
        if kinds.peek().is_some() && kinds.all(|(_, exponents)| stated == exponents) {
            redundant.insert(id);
        } else {
            differing.insert(id);
        }
    }
    redundant.retain(|id| !differing.contains(id));
    redundant
}

/// Document length-unit scale for unscoped geometry, native record, and optional loss.
pub(super) struct DocumentLengthUnitOutcome {
    pub(super) scale: PositiveReal,
    pub(super) record: StepLengthUnitRecord,
    pub(super) loss: Option<LossNote>,
}

/// Resolve the document's length unit declarations across contexts and unscoped records.
pub(super) fn resolve_document_length_unit(
    exchange: &Exchange,
    ctx: &DecodeContext<'_>,
) -> Result<DocumentLengthUnitOutcome, CodecError> {
    let mut contexts = Vec::new();
    let mut context_scales = Vec::new();
    let mut first_unresolved: Option<(u64, String, &'static str)> = None;
    let mut first_conflicting_context: Option<u64> = None;

    for (&context_id, record) in exchange.records() {
        let Some(units) = record
            .partial("GLOBAL_UNIT_ASSIGNED_CONTEXT")
            .and_then(|partial| partial.parameters.first())
            .and_then(Value::list)
        else {
            continue;
        };
        let mut unit_ids = Vec::new();
        for id in units.iter().filter_map(Value::reference) {
            if exchange
                .records()
                .get(id)
                .is_some_and(|unit| unit.partial("LENGTH_UNIT").is_some())
            {
                unit_ids.push(id);
            }
        }
        if unit_ids.is_empty() {
            continue;
        }
        let mut decls = Vec::with_capacity(unit_ids.len());
        let mut scales = Vec::new();
        let mut has_unresolved = false;
        for id in unit_ids {
            let (decl, scale) = describe_length_unit(id, exchange, &mut BTreeSet::new(), ctx)?;
            if let Some(scale) = scale {
                scales.push(scale);
            } else {
                has_unresolved = true;
                if first_unresolved.is_none() {
                    let reason = match &decl {
                        StepLengthUnitDecl::Unresolved { reason, .. } => reason.clone(),
                        _ => String::from("length unit did not resolve"),
                    };
                    first_unresolved = Some((id, reason, "LENGTH_UNIT"));
                }
            }
            decls.push(decl);
        }
        let (status, factor_to_mm) = if has_unresolved {
            (StepLengthUnitStatus::Unresolved, None)
        } else if let Some(scale) = unique_scale(&scales) {
            context_scales.push(scale);
            (StepLengthUnitStatus::Declared, Some(scale.get()))
        } else {
            if first_conflicting_context.is_none() {
                first_conflicting_context = Some(context_id);
            }
            (StepLengthUnitStatus::Conflicting, None)
        };
        contexts.push(StepContextLengthUnit {
            context_entity: format!("#{context_id}"),
            status,
            factor_to_mm,
            units: decls,
        });
    }

    let id = crate::ids::file(
        crate::ids::kind!("length-unit"),
        crate::ids::key_word!("document"),
    );

    if !contexts.is_empty() {
        if let Some((unit_id, reason, tag)) = first_unresolved {
            let note = with_record_provenance(
                StepLossCode::DocumentLengthUnitUnresolved.note(UNRESOLVED_MESSAGE),
                exchange,
                unit_id,
                tag,
            );
            return Ok(DocumentLengthUnitOutcome {
                scale: PositiveReal::ONE,
                record: StepLengthUnitRecord {
                    id,
                    status: StepLengthUnitStatus::Unresolved,
                    assumed_default: Some(ASSUMED_DEFAULT_NAME.to_owned()),
                    factor_to_mm: 1.0,
                    declared: None,
                    reason: Some(reason),
                    contexts,
                    unscoped_units: Vec::new(),
                },
                loss: Some(note),
            });
        }
        if first_conflicting_context.is_none() {
            if let Some(scale) = unique_scale(&context_scales) {
                let declared = contexts
                    .first()
                    .and_then(|context| context.units.first())
                    .cloned();
                return Ok(DocumentLengthUnitOutcome {
                    scale,
                    record: StepLengthUnitRecord {
                        id,
                        status: StepLengthUnitStatus::Declared,
                        assumed_default: None,
                        factor_to_mm: scale.get(),
                        declared,
                        reason: None,
                        contexts,
                        unscoped_units: Vec::new(),
                    },
                    loss: None,
                });
            }
        }
        let conflict_id = first_conflicting_context.or_else(|| {
            contexts
                .first()
                .and_then(|context| context.context_entity.strip_prefix('#')?.parse().ok())
        });
        let mut note = StepLossCode::DocumentLengthUnitUnresolved.note(UNRESOLVED_MESSAGE);
        if let Some(conflict_id) = conflict_id {
            note =
                with_record_provenance(note, exchange, conflict_id, "GLOBAL_UNIT_ASSIGNED_CONTEXT");
        }
        return Ok(DocumentLengthUnitOutcome {
            scale: PositiveReal::ONE,
            record: StepLengthUnitRecord {
                id,
                status: StepLengthUnitStatus::Conflicting,
                assumed_default: Some(ASSUMED_DEFAULT_NAME.to_owned()),
                factor_to_mm: 1.0,
                declared: None,
                reason: Some("representation contexts declare conflicting length units".to_owned()),
                contexts,
                unscoped_units: Vec::new(),
            },
            loss: Some(note),
        });
    }

    // No `GLOBAL_UNIT_ASSIGNED_CONTEXT` supplied a `LENGTH_UNIT`. Examine unscoped
    // `LENGTH_UNIT` records if any exist; otherwise assume millimetre default.
    let mut unscoped_units = Vec::new();
    let mut unscoped_scales = Vec::new();
    let mut first_unscoped_id = None;
    for (&unit_id, _) in exchange
        .records()
        .iter()
        .filter(|(_, record)| record.partial("LENGTH_UNIT").is_some())
    {
        if first_unscoped_id.is_none() {
            first_unscoped_id = Some(unit_id);
        }
        let (decl, scale) = describe_length_unit(unit_id, exchange, &mut BTreeSet::new(), ctx)?;
        if let Some(scale) = scale {
            unscoped_scales.push(scale);
        } else if first_unresolved.is_none() {
            let reason = match &decl {
                StepLengthUnitDecl::Unresolved { reason, .. } => reason.clone(),
                _ => String::from("length unit did not resolve"),
            };
            first_unresolved = Some((unit_id, reason, "LENGTH_UNIT"));
        }
        unscoped_units.push(decl);
    }

    if unscoped_units.is_empty() {
        return Ok(DocumentLengthUnitOutcome {
            scale: PositiveReal::ONE,
            record: StepLengthUnitRecord {
                id,
                status: StepLengthUnitStatus::Unspecified,
                assumed_default: Some(ASSUMED_DEFAULT_NAME.to_owned()),
                factor_to_mm: 1.0,
                declared: None,
                reason: None,
                contexts,
                unscoped_units,
            },
            // An exchange with no instance states no length to scale.
            loss: (!exchange.records().is_empty())
                .then(|| StepLossCode::DocumentLengthUnitAssumed.note(ASSUMED_MESSAGE)),
        });
    }

    if let Some((unit_id, reason, tag)) = first_unresolved {
        let note = with_record_provenance(
            StepLossCode::DocumentLengthUnitUnresolved.note(UNRESOLVED_MESSAGE),
            exchange,
            unit_id,
            tag,
        );
        return Ok(DocumentLengthUnitOutcome {
            scale: PositiveReal::ONE,
            record: StepLengthUnitRecord {
                id,
                status: StepLengthUnitStatus::Unresolved,
                assumed_default: Some(ASSUMED_DEFAULT_NAME.to_owned()),
                factor_to_mm: 1.0,
                declared: None,
                reason: Some(reason),
                contexts,
                unscoped_units,
            },
            loss: Some(note),
        });
    }

    if let Some(scale) = unique_scale(&unscoped_scales) {
        let declared = unscoped_units.first().cloned();
        return Ok(DocumentLengthUnitOutcome {
            scale,
            record: StepLengthUnitRecord {
                id,
                status: StepLengthUnitStatus::Declared,
                assumed_default: None,
                factor_to_mm: scale.get(),
                declared,
                reason: None,
                contexts,
                unscoped_units,
            },
            loss: None,
        });
    }

    let mut note = StepLossCode::DocumentLengthUnitUnresolved.note(UNRESOLVED_MESSAGE);
    if let Some(unit_id) = first_unscoped_id {
        note = with_record_provenance(note, exchange, unit_id, "LENGTH_UNIT");
    }
    Ok(DocumentLengthUnitOutcome {
        scale: PositiveReal::ONE,
        record: StepLengthUnitRecord {
            id,
            status: StepLengthUnitStatus::Conflicting,
            assumed_default: Some(ASSUMED_DEFAULT_NAME.to_owned()),
            factor_to_mm: 1.0,
            declared: None,
            reason: Some(
                "unscoped LENGTH_UNIT records declare conflicting length units".to_owned(),
            ),
            contexts,
            unscoped_units,
        },
        loss: Some(note),
    })
}

fn with_record_provenance(
    loss: LossNote,
    exchange: &Exchange,
    record_id: u64,
    tag: &str,
) -> LossNote {
    let Some(record) = exchange.records().get(record_id) else {
        return loss;
    };
    loss.with_provenance(
        SourceProvenance::root(
            crate::dialect::registry_ids::FORMAT,
            u64_from_index(record.span.start),
        )
        .with_tag(tag),
    )
}

/// Resolve one STEP `LENGTH_UNIT` entity to its structured declaration and mm scale.
pub(super) fn describe_length_unit(
    id: u64,
    exchange: &Exchange,
    active: &mut BTreeSet<u64>,
    ctx: &DecodeContext<'_>,
) -> Result<(StepLengthUnitDecl, Option<PositiveReal>), CodecError> {
    let _depth = ctx.enter_nested("step_length_unit_scale_walk")?;
    let source_entity = format!("#{id}");
    if !active.insert(id) {
        return Ok((
            StepLengthUnitDecl::Unresolved {
                source_entity,
                reason: "cyclic conversion-based unit chain".to_owned(),
                name: None,
                unit: None,
                prefix: None,
                conversion_factor: None,
                reference_unit: None,
            },
            None,
        ));
    }

    let result = describe_length_unit_inner(id, &source_entity, exchange, active, ctx);
    active.remove(&id);
    result
}

fn describe_length_unit_inner(
    id: u64,
    source_entity: &str,
    exchange: &Exchange,
    active: &mut BTreeSet<u64>,
    ctx: &DecodeContext<'_>,
) -> Result<(StepLengthUnitDecl, Option<PositiveReal>), CodecError> {
    let Some(record) = exchange.records().get(id) else {
        return Ok((
            StepLengthUnitDecl::Unresolved {
                source_entity: source_entity.to_owned(),
                reason: "missing referenced length-unit record".to_owned(),
                name: None,
                unit: None,
                prefix: None,
                conversion_factor: None,
                reference_unit: None,
            },
            None,
        ));
    };

    if let Some(unit) = record.partial("SI_UNIT") {
        let si_name = unit
            .parameters
            .get(1)
            .and_then(Value::enumeration)
            .map(str::to_owned);
        let (prefix, prefix_scale, prefix_error) = match unit.parameters.first() {
            Some(Value::Omitted) => (None, Some(1.0), None),
            Some(Value::Enumeration(prefix)) => {
                let scale = si_prefix(prefix.as_str());
                let error = scale
                    .is_none()
                    .then(|| format!("unsupported SI_UNIT prefix .{}.", prefix.as_str()));
                (Some(prefix.as_str().to_owned()), scale, error)
            }
            _ => (
                None,
                None,
                Some("invalid SI_UNIT prefix parameter".to_owned()),
            ),
        };
        if si_name.as_deref() == Some("METRE") {
            if let Some(factor) = prefix_scale.and_then(|p| PositiveReal::new(p * 1000.0)) {
                return Ok((
                    StepLengthUnitDecl::Si {
                        source_entity: source_entity.to_owned(),
                        unit: "METRE".to_owned(),
                        prefix,
                        factor_to_mm: factor.get(),
                    },
                    Some(factor),
                ));
            }
            return Ok((
                StepLengthUnitDecl::Unresolved {
                    source_entity: source_entity.to_owned(),
                    reason: prefix_error
                        .unwrap_or_else(|| "SI_UNIT factor is not positive and finite".to_owned()),
                    name: None,
                    unit: si_name,
                    prefix,
                    conversion_factor: None,
                    reference_unit: None,
                },
                None,
            ));
        }
        let reason = match si_name.as_deref() {
            Some(other) => format!("unsupported SI_UNIT name .{other}."),
            None => "missing SI_UNIT name".to_owned(),
        };
        return Ok((
            StepLengthUnitDecl::Unresolved {
                source_entity: source_entity.to_owned(),
                reason,
                name: None,
                unit: si_name,
                prefix,
                conversion_factor: None,
                reference_unit: None,
            },
            None,
        ));
    }

    if let Some(unit) = record.partial("CONVERSION_BASED_UNIT") {
        let name = unit.parameters.first().and_then(|value| match value {
            Value::String(bytes) => exchange.decode_string(bytes.as_ref()).ok(),
            _ => None,
        });
        let factor_id = unit.parameters.get(1).and_then(Value::reference);
        let factor_record = factor_id.and_then(|fid| exchange.records().get(fid));
        let raw_value =
            factor_record.and_then(|factor| record_values(factor).find_map(ValueExt::typed_number));
        let finite_value = raw_value.filter(|v| v.is_finite()).map(|v| v + 0.0);
        let base_id = factor_record.and_then(|factor| {
            factor
                .partials
                .iter()
                .flat_map(|partial| &partial.parameters)
                .find_map(Value::reference)
        });
        let (base_decl, base_scale) = match base_id {
            Some(base_id) => {
                let (decl, scale) = describe_length_unit(base_id, exchange, active, ctx)?;
                (Some(decl), scale)
            }
            None => (None, None),
        };

        if let (Some(value), Some(base_decl), Some(base_scale)) =
            (raw_value, base_decl.as_ref(), base_scale)
        {
            if let Some(effective) = PositiveReal::new(value * base_scale.get()) {
                return Ok((
                    StepLengthUnitDecl::ConversionBased {
                        source_entity: source_entity.to_owned(),
                        name: name.unwrap_or_default(),
                        conversion_factor: value + 0.0,
                        reference_unit: Box::new(base_decl.clone()),
                        factor_to_mm: effective.get(),
                    },
                    Some(effective),
                ));
            }
        }

        let reason = if factor_id.is_none() {
            "CONVERSION_BASED_UNIT missing conversion factor reference".to_owned()
        } else if factor_record.is_none() {
            "CONVERSION_BASED_UNIT references missing conversion factor record".to_owned()
        } else if raw_value.is_none() {
            "CONVERSION_BASED_UNIT conversion factor missing numeric value".to_owned()
        } else if !raw_value.is_some_and(|v| v.is_finite() && v > 0.0) {
            "CONVERSION_BASED_UNIT conversion factor must be positive and finite".to_owned()
        } else if base_id.is_none() {
            "CONVERSION_BASED_UNIT conversion factor missing reference unit".to_owned()
        } else if base_scale.is_none() {
            match &base_decl {
                Some(StepLengthUnitDecl::Unresolved { reason, .. }) => {
                    format!("CONVERSION_BASED_UNIT reference unit did not resolve ({reason})")
                }
                _ => "CONVERSION_BASED_UNIT reference unit did not resolve".to_owned(),
            }
        } else {
            "CONVERSION_BASED_UNIT effective millimetre factor is not positive and finite"
                .to_owned()
        };

        return Ok((
            StepLengthUnitDecl::Unresolved {
                source_entity: source_entity.to_owned(),
                reason,
                name,
                unit: None,
                prefix: None,
                conversion_factor: finite_value,
                reference_unit: base_decl.map(Box::new),
            },
            None,
        ));
    }

    let name = record
        .partial("CONTEXT_DEPENDENT_UNIT")
        .and_then(|unit| unit.parameters.first())
        .and_then(|value| match value {
            Value::String(bytes) => exchange.decode_string(bytes.as_ref()).ok(),
            _ => None,
        });
    Ok((
        StepLengthUnitDecl::Unresolved {
            source_entity: source_entity.to_owned(),
            reason: "LENGTH_UNIT has neither SI_UNIT nor CONVERSION_BASED_UNIT".to_owned(),
            name,
            unit: None,
            prefix: None,
            conversion_factor: None,
            reference_unit: None,
        },
        None,
    ))
}

/// Neutral length symbol for a resolved STEP `LENGTH_UNIT`, when one exists.
pub(super) fn length_unit_symbol(decl: &StepLengthUnitDecl) -> Option<UnitSymbol> {
    match decl {
        StepLengthUnitDecl::Si { unit, prefix, .. } if unit == "METRE" => match prefix.as_deref() {
            Some("NANO") => Some(UnitSymbol::Nm),
            Some("MICRO") => Some(UnitSymbol::Um),
            Some("MILLI") => Some(UnitSymbol::Mm),
            Some("CENTI") => Some(UnitSymbol::Cm),
            None => Some(UnitSymbol::M),
            Some("KILO") => Some(UnitSymbol::Km),
            _ => None,
        },
        StepLengthUnitDecl::ConversionBased {
            name, factor_to_mm, ..
        } => {
            let trimmed = name.trim();
            let candidate = if trimmed.eq_ignore_ascii_case("inch")
                || trimmed.eq_ignore_ascii_case("inches")
                || trimmed.eq_ignore_ascii_case("in")
            {
                Some((UnitSymbol::In, 25.4))
            } else if trimmed.eq_ignore_ascii_case("foot")
                || trimmed.eq_ignore_ascii_case("feet")
                || trimmed.eq_ignore_ascii_case("ft")
            {
                Some((UnitSymbol::Ft, 304.8))
            } else if trimmed.eq_ignore_ascii_case("yard")
                || trimmed.eq_ignore_ascii_case("yards")
                || trimmed.eq_ignore_ascii_case("yd")
            {
                Some((UnitSymbol::Yd, 914.4))
            } else if trimmed.eq_ignore_ascii_case("mile")
                || trimmed.eq_ignore_ascii_case("miles")
                || trimmed.eq_ignore_ascii_case("mi")
            {
                Some((UnitSymbol::Mi, 1_609_344.0))
            } else {
                None
            };
            candidate.and_then(|(symbol, expected): (UnitSymbol, f64)| {
                let tol = super::EPS_GEOMETRY_READ_EXACT_GEOMETRY * expected.max(1.0);
                ((*factor_to_mm - expected).abs() <= tol).then_some(symbol)
            })
        }
        _ => None,
    }
}

/// Neutral length symbol for one representation context when every `LENGTH_UNIT`
/// in that context resolves to the same [`UnitSymbol`].
pub(in crate::reader) fn context_length_unit_symbol(
    context_id: u64,
    exchange: &Exchange,
    ctx: &DecodeContext<'_>,
) -> Result<Option<UnitSymbol>, CodecError> {
    let Some(units) = exchange
        .records()
        .get(context_id)
        .and_then(|record| record.partial("GLOBAL_UNIT_ASSIGNED_CONTEXT"))
        .and_then(|partial| partial.parameters.first())
        .and_then(Value::list)
    else {
        return Ok(None);
    };
    let mut resolved = Vec::new();
    for id in units.iter().filter_map(Value::reference) {
        if exchange
            .records()
            .get(id)
            .is_none_or(|unit| unit.partial("LENGTH_UNIT").is_none())
        {
            continue;
        }
        let (decl, scale) = describe_length_unit(id, exchange, &mut BTreeSet::new(), ctx)?;
        if scale.is_none() {
            return Ok(None);
        }
        let Some(symbol) = length_unit_symbol(&decl) else {
            return Ok(None);
        };
        resolved.push(symbol);
    }
    let Some(&first) = resolved.first() else {
        return Ok(None);
    };
    Ok(resolved
        .iter()
        .all(|&symbol| symbol == first)
        .then_some(first))
}

/// Neutral plane-angle symbol for one representation context when every
/// `PLANE_ANGLE_UNIT` in that context resolves to the same [`UnitSymbol`].
pub(in crate::reader) fn context_angle_unit_symbol(
    context_id: u64,
    exchange: &Exchange,
) -> Option<UnitSymbol> {
    let units = exchange
        .records()
        .get(context_id)?
        .partial("GLOBAL_UNIT_ASSIGNED_CONTEXT")?
        .parameters
        .first()?
        .list()?;
    let mut resolved = Vec::new();
    for id in units.iter().filter_map(Value::reference) {
        let Some(record) = exchange.records().get(id) else {
            continue;
        };
        if record.partial("PLANE_ANGLE_UNIT").is_none() {
            continue;
        }
        let symbol = angle_unit_symbol(record, exchange)?;
        resolved.push(symbol);
    }
    let &first = resolved.first()?;
    resolved
        .iter()
        .all(|&symbol| symbol == first)
        .then_some(first)
}

fn angle_unit_symbol(record: &RawRecord, exchange: &Exchange) -> Option<UnitSymbol> {
    if let Some(unit) = record.partial("SI_UNIT") {
        if unit.parameters.get(1).and_then(Value::enumeration) == Some("RADIAN")
            && matches!(unit.parameters.first(), Some(Value::Omitted))
        {
            return Some(UnitSymbol::Rad);
        }
        return None;
    }
    if super::is_degree_unit(record, exchange) {
        return Some(UnitSymbol::Deg);
    }
    if let Some(Value::String(bytes)) = record
        .partial("CONVERSION_BASED_UNIT")
        .and_then(|unit| unit.parameters.first())
    {
        if exchange
            .decode_string(bytes.as_ref())
            .is_ok_and(|name| name.trim().eq_ignore_ascii_case("grad"))
        {
            return Some(UnitSymbol::Grad);
        }
    }
    None
}
