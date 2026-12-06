// SPDX-License-Identifier: Apache-2.0
//! Model parameters: section dimensions and relation assignments.
//!
//! A section dimension stores a number and no text, so its definition is that
//! number as a literal in the definition's authoring unit. A relation
//! assignment keeps its Creo text, with each parameter the decoder resolved
//! as a reference, except a literal in a unit the file states that the value
//! confirms, which is a one-literal expression, and an assignment whose whole
//! text is one resolved parameter of the same kind, which is that reference.
//! The decode report names, in one `design.parameter-reference-as-text` note,
//! each parameter whose text names a parameter the decoder left out of its
//! dependencies because it closes a cycle.

use std::collections::{BTreeMap, BTreeSet};
use std::num::NonZeroI8;

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::text::NonBlankString;
use cadmpeg_core::CodecError;
use cadmpeg_ir::design::dimension::{Dimension, ParameterRef, RefTarget};
use cadmpeg_ir::design::expr::{
    Expression, ExpressionDialect, ExpressionToken, Neutral, Node, UnaryOp,
};
use cadmpeg_ir::design::ids::{FeatureId, ParameterId};
use cadmpeg_ir::design::ops::sketch::{RadialMeasure, SketchRelation};
use cadmpeg_ir::design::parameter::{
    DesignParameter, DimensionDisplay, ParameterDefinition, ParameterOwner, ParameterValue,
};
use cadmpeg_ir::design::units::{Quantity, Unit, UnitFactor, UnitSymbol, ValueKind};
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::ids::ProductDefinitionId;
use cadmpeg_ir::native::native_record_id;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::{FiniteReal, NonNegativeReal};

use super::sketches::Owners;
use crate::decode::parameter::{Parameter, ParameterReading, ParameterSource};
use crate::feature::definitions::DimensionUnit;
use crate::loss::{CreoLossCode, NAMED_INSTANCES_PER_NOTE};

const FIRST_POWER: NonZeroI8 = match NonZeroI8::new(1) {
    Some(power) => power,
    None => NonZeroI8::MAX,
};

/// Relative agreement a literal in its unit needs with the stored value.
const LITERAL_AGREEMENT: f64 = 1e-12;

/// Millimetres in one nanometre.
const MILLIMETRES_PER_NANOMETRE: f64 = 1e-6;

/// States every parameter of the file as a parameter of `definition`, whose
/// lengths are authored in `length_unit`, and adds to `losses` the note naming
/// those whose text names a parameter of a cycle. A section dimension takes
/// its row in its definition's dimension table as its position, where the
/// section dimensions of its owner come from one table. Curve-program
/// parameters keep the order of their assignments when they form the owner's
/// only source list.
pub(super) fn project(
    ctx: &DecodeContext<'_>,
    ir: &mut CadIr,
    parameters: &[Parameter],
    owners: &Owners<'_>,
    length_unit: UnitSymbol,
    definition: &ProductDefinitionId,
    losses: &mut Vec<LossNote>,
) -> Result<(), CodecError> {
    let targets = parameters
        .iter()
        .map(|parameter| {
            let target = Target {
                name: &parameter.name,
                kind: kind(parameter),
            };
            (&parameter.id, target)
        })
        .collect::<BTreeMap<_, _>>();
    let positions = positions(parameters, owners);
    let mut as_text = Vec::new();
    let mut unread_kinds = Vec::new();
    for parameter in parameters {
        ctx.charge_entities(1, "project Creo v11 parameter")?;
        let mut design = project_parameter(parameter, owners, definition, length_unit, &targets);
        if let ParameterSource::Dimension { dimension, .. } = &parameter.source {
            if dimension.unit() == DimensionUnit::SchemaDefined {
                unread_kinds.push(format!(
                    "{} (type {})",
                    parameter.id, dimension.dimension_type
                ));
            }
        }
        design.position = positions.get(&parameter.id).copied();
        if let ParameterSource::Assignment { cyclic, .. } = &parameter.source {
            if !cyclic.is_empty() {
                let names = cyclic
                    .iter()
                    .map(|name| format!("cyclic {name}"))
                    .collect::<Vec<_>>();
                as_text.push(format!("{} ({})", parameter.id, names.join(", ")));
            }
        }
        ir.design.parameters.push(design);
    }
    for names in unread_kinds.chunks(NAMED_INSTANCES_PER_NOTE) {
        losses.push(CreoLossCode::DesignParameterKindUnresolved.note(format!(
            "Section dimension parameter kinds are unresolved; their stored type and values remain native: {}",
            names.join(", ")
        )));
    }
    if !as_text.is_empty() {
        let more = if as_text.len() > NAMED_INSTANCES_PER_NOTE {
            ", ..."
        } else {
            ""
        };
        losses.push(CreoLossCode::DesignParameterReferenceAsText.note(format!(
            "{} parameters hold a parameter that closes a cycle of their relation as text and \
             state no dependency on it (each with the names it holds as text): {}{more}",
            as_text.len(),
            as_text
                .iter()
                .take(NAMED_INSTANCES_PER_NOTE)
                .map(String::as_str)
                .collect::<Vec<_>>()
                .join(", ")
        )));
    }
    Ok(())
}

/// What an expression needs of a parameter it references.
struct Target<'a> {
    name: &'a str,
    kind: Option<ValueKind>,
}

/// The row of each section dimension of `parameters` in its definition's
/// dimension table, or the order of a curve program's parameter assignments,
/// where the parameters of its owner come from one source list.
fn positions<'a>(
    parameters: &'a [Parameter],
    owners: &Owners<'_>,
) -> BTreeMap<&'a ParameterId, u32> {
    #[derive(PartialEq, Eq, PartialOrd, Ord)]
    enum Table<'a> {
        Dimension(u32),
        Assignment(&'a str),
    }
    let rows = parameters
        .iter()
        .filter_map(|parameter| match &parameter.source {
            ParameterSource::Dimension {
                definition, row, ..
            } => Some((parameter, *definition, u32::try_from(*row).ok()?)),
            ParameterSource::Assignment { .. } => None,
        })
        .collect::<Vec<_>>();
    let mut tables = BTreeMap::<&FeatureId, BTreeSet<Table<'_>>>::new();
    for (parameter, table, _) in &rows {
        tables
            .entry(owners.stated(&parameter.owner))
            .or_default()
            .insert(Table::Dimension(*table));
    }
    let mut assignments = BTreeMap::<(&FeatureId, &str), Vec<(&ParameterId, usize)>>::new();
    for parameter in parameters {
        let ParameterSource::Assignment { assignment, .. } = &parameter.source else {
            continue;
        };
        let owner = owners.stated(&parameter.owner);
        let table = parameter.native_ref.as_str();
        tables
            .entry(owner)
            .or_default()
            .insert(Table::Assignment(table));
        assignments
            .entry((owner, table))
            .or_default()
            .push((&parameter.id, assignment.offset));
    }
    let mut positions = rows
        .iter()
        .filter(|(parameter, ..)| tables[owners.stated(&parameter.owner)].len() == 1)
        .map(|(parameter, _, row)| (&parameter.id, *row))
        .collect::<BTreeMap<_, _>>();
    for ((owner, _), mut rows) in assignments {
        if tables[owner].len() != 1 {
            continue;
        }
        rows.sort_by_key(|(_, offset)| *offset);
        if rows.windows(2).any(|pair| pair[0].1 == pair[1].1) {
            continue;
        }
        for (index, (id, _)) in rows.into_iter().enumerate() {
            if let Ok(index) = u32::try_from(index) {
                positions.insert(id, index);
            }
        }
    }
    positions
}

/// Clears the presentation of a parameter whose binding radial dimension
/// already measures it (§5.12): a parameter a diameter binds has no
/// `display`, and one a radius binds states only a diameter presentation.
pub(super) fn omit_measured_display(ir: &mut CadIr) {
    let mut measured = BTreeMap::<&ParameterId, RadialMeasure>::new();
    for constraint in &ir.design.sketch_constraints {
        let SketchRelation::Radial {
            measure,
            value: Dimension::Parameter(parameter) | Dimension::Negated(parameter),
            ..
        } = &constraint.relation
        else {
            continue;
        };
        let entry = measured.entry(parameter).or_insert(*measure);
        if *measure == RadialMeasure::Diameter {
            *entry = RadialMeasure::Diameter;
        }
    }
    for parameter in &mut ir.design.parameters {
        let omitted = match measured.get(&parameter.id) {
            Some(RadialMeasure::Diameter) => true,
            Some(RadialMeasure::Radius) => parameter.display == Some(DimensionDisplay::Radius),
            _ => false,
        };
        if omitted {
            parameter.display = None;
        }
    }
}

fn project_parameter(
    parameter: &Parameter,
    owners: &Owners<'_>,
    scope: &ProductDefinitionId,
    length_unit: UnitSymbol,
    targets: &BTreeMap<&ParameterId, Target<'_>>,
) -> DesignParameter {
    let kind = kind(parameter);
    let value = value(parameter);
    let unit = declared_unit(parameter).filter(|unit| quantity(unit) == quantity_of(kind.as_ref()));
    let (expression, display) = match &parameter.source {
        ParameterSource::Dimension { dimension, .. } => (
            match kind {
                Some(_) => stored_number(parameter.reading.as_ref(), length_unit),
                None => unread(),
            },
            match dimension.dimension_type {
                0x03 => Some(DimensionDisplay::Radius),
                0x04 => Some(DimensionDisplay::Diameter),
                _ => None,
            },
        ),
        ParameterSource::Assignment { assignment, .. } => (
            relation(
                parameter,
                &assignment.expression,
                targets,
                kind.as_ref(),
                value.as_ref(),
                unit.as_ref(),
            ),
            None,
        ),
    };
    DesignParameter {
        id: parameter.id.clone(),
        scope: scope.clone(),
        owner: Some(ParameterOwner::Feature(
            owners.stated(&parameter.owner).clone(),
        )),
        position: None,
        name: NonBlankString::new(parameter.name.clone()),
        kind,
        unit,
        definition: ParameterDefinition::Expression(expression),
        value,
        display,
        tolerance: None,
        decimals: None,
        comment: None,
        native_options: BTreeMap::new(),
        source_settings: BTreeMap::new(),
        native_ref: native_record_id(parameter.native_ref.clone()),
    }
}

/// The quantity a section dimension measures, or the quantity of a relation's
/// value. A relation without a value has the quantity of the unit it declares
/// for its target. A temperature has no quantity of the vocabulary. `None` is
/// a dimension whose type gives no unit, and a relation with no value and no
/// declared unit.
fn kind(parameter: &Parameter) -> Option<ValueKind> {
    if let ParameterSource::Dimension { dimension, .. } = &parameter.source {
        if dimension.unit() == DimensionUnit::SchemaDefined {
            return None;
        }
    }
    match &parameter.reading {
        Some(ParameterReading::Length(_)) => Some(ValueKind::Quantity(Quantity::LENGTH)),
        Some(ParameterReading::Angle(_)) => Some(ValueKind::Quantity(Quantity::ANGLE)),
        Some(ParameterReading::Real(_)) => Some(ValueKind::Quantity(Quantity::REAL)),
        Some(ParameterReading::Text(_)) => Some(ValueKind::Text),
        Some(ParameterReading::Quantity(value)) => {
            let [length, mass, time, angle, temperature] = value.powers();
            Some(
                NonBlankString::new("creo:temperature")
                    .filter(|_| temperature != 0)
                    .map_or(
                        ValueKind::Quantity(Quantity {
                            length,
                            mass,
                            angle,
                            time,
                        }),
                        ValueKind::Native,
                    ),
            )
        }
        None => match &parameter.source {
            ParameterSource::Dimension { dimension, .. } => match dimension.unit() {
                DimensionUnit::Radians => Some(Quantity::ANGLE),
                DimensionUnit::Millimeters => Some(Quantity::LENGTH),
                DimensionUnit::SchemaDefined => None,
            },
            ParameterSource::Assignment { .. } => {
                declared_unit(parameter).and_then(|unit| quantity(&unit))
            }
        }
        .map(ValueKind::Quantity),
    }
}

fn value(parameter: &Parameter) -> Option<ParameterValue> {
    match parameter.reading.as_ref()? {
        ParameterReading::Length(value) => FiniteReal::new(value.get()).map(ParameterValue::Number),
        ParameterReading::Angle(value) => FiniteReal::new(value.get()).map(ParameterValue::Number),
        ParameterReading::Real(value) => Some(ParameterValue::Number(*value)),
        ParameterReading::Text(value) => Some(ParameterValue::Text(value.clone())),
        ParameterReading::Quantity(value) => {
            let [.., temperature] = value.powers();
            FiniteReal::new(value.value())
                .filter(|_| temperature == 0)
                .map(ParameterValue::Number)
        }
    }
}

fn quantity_of(kind: Option<&ValueKind>) -> Option<Quantity> {
    match kind? {
        ValueKind::Quantity(quantity) => Some(*quantity),
        ValueKind::Integer | ValueKind::Boolean | ValueKind::Text | ValueKind::Native(_) => None,
    }
}

/// The unit a relation declares for its target, where it is one symbol of
/// the vocabulary.
fn declared_unit(parameter: &Parameter) -> Option<Unit> {
    match &parameter.source {
        ParameterSource::Dimension { .. } => None,
        ParameterSource::Assignment { assignment, .. } => assignment
            .parameter_target()
            .and_then(|(_, unit)| unit)
            .and_then(creo_symbol)
            .map(single),
    }
}

fn single(symbol: UnitSymbol) -> Unit {
    Unit(vec![UnitFactor {
        symbol,
        power: FIRST_POWER,
    }])
}

/// A Creo unit name of one vocabulary symbol.
fn creo_symbol(name: &str) -> Option<UnitSymbol> {
    Some(match name.trim().to_ascii_lowercase().as_str() {
        "nm" => UnitSymbol::Nm,
        "um" | "micron" => UnitSymbol::Um,
        "mm" => UnitSymbol::Mm,
        "cm" => UnitSymbol::Cm,
        "m" => UnitSymbol::M,
        "km" => UnitSymbol::Km,
        "in" | "inch" => UnitSymbol::In,
        "ft" | "foot" => UnitSymbol::Ft,
        "yd" => UnitSymbol::Yd,
        "mi" => UnitSymbol::Mi,
        "rad" | "radian" => UnitSymbol::Rad,
        "deg" | "degree" => UnitSymbol::Deg,
        "s" | "sec" => UnitSymbol::S,
        "min" => UnitSymbol::Min,
        "h" | "hr" => UnitSymbol::H,
        "g" => UnitSymbol::G,
        "kg" => UnitSymbol::Kg,
        "lbm" => UnitSymbol::Lb,
        _ => return None,
    })
}

fn quantity(unit: &Unit) -> Option<Quantity> {
    let mut quantity = Quantity::REAL;
    for factor in &unit.0 {
        let slot = match factor.symbol {
            UnitSymbol::Rad
            | UnitSymbol::Deg
            | UnitSymbol::Grad
            | UnitSymbol::Arcmin
            | UnitSymbol::Arcsec
            | UnitSymbol::Rev => &mut quantity.angle,
            UnitSymbol::S | UnitSymbol::Min | UnitSymbol::H => &mut quantity.time,
            UnitSymbol::G | UnitSymbol::Kg | UnitSymbol::Lb => &mut quantity.mass,
            UnitSymbol::Nm
            | UnitSymbol::Um
            | UnitSymbol::Mm
            | UnitSymbol::Cm
            | UnitSymbol::M
            | UnitSymbol::Km
            | UnitSymbol::In
            | UnitSymbol::Ft
            | UnitSymbol::Yd
            | UnitSymbol::Mi => &mut quantity.length,
        };
        *slot = slot.checked_add(factor.power.get())?;
    }
    Some(quantity)
}

/// The canonical value of one unit of a length or angle symbol.
fn canonical_factor(symbol: UnitSymbol) -> Option<f64> {
    Some(match symbol {
        UnitSymbol::Nm => MILLIMETRES_PER_NANOMETRE,
        UnitSymbol::Um => 1e-3,
        UnitSymbol::Mm | UnitSymbol::Rad => 1.0,
        UnitSymbol::Cm => 10.0,
        UnitSymbol::M => 1000.0,
        UnitSymbol::Km => 1e6,
        UnitSymbol::In => 25.4,
        UnitSymbol::Ft => 304.8,
        UnitSymbol::Yd => 914.4,
        UnitSymbol::Mi => 1_609_344.0,
        UnitSymbol::Deg => std::f64::consts::PI / 180.0,
        _ => return None,
    })
}

/// The literal of a number the file stores with no text: a length in the
/// definition's authoring unit, an angle in the stored radian, a real with no
/// unit. A number the decoder does not read is text of which nothing is read.
fn stored_number(reading: Option<&ParameterReading>, length_unit: UnitSymbol) -> Expression {
    let (stored, unit) = match reading {
        Some(ParameterReading::Length(value)) => (value.get(), Some(length_unit)),
        Some(ParameterReading::Angle(value)) => (value.get(), Some(UnitSymbol::Rad)),
        Some(ParameterReading::Real(value)) => (value.get(), None),
        Some(ParameterReading::Text(_) | ParameterReading::Quantity(_)) | None => {
            return unread();
        }
    };
    let Some(factor) = unit.map_or(Some(1.0), canonical_factor) else {
        return unread();
    };
    let fifteen = |number: f64| format!("{:.14e}", number * factor);
    let number = stored.abs() / factor;
    let shortest = (0..17)
        .filter_map(|places| format!("{number:.places$e}").parse::<f64>().ok())
        .find(|decimal| fifteen(*decimal) == format!("{:.14e}", stored.abs()))
        .unwrap_or(number);
    let Some(value) = NonNegativeReal::new(shortest) else {
        return unread();
    };
    let literal = Node::Number {
        value,
        unit: unit.map_or_else(|| Unit(Vec::new()), single),
    };
    Expression::Neutral(Neutral(if stored < 0.0 {
        Node::Unary {
            op: UnaryOp::Negate,
            operand: Box::new(literal),
        }
    } else {
        literal
    }))
}

/// An expression of whose text the decoder read nothing.
const fn unread() -> Expression {
    Expression::Source {
        dialect: ExpressionDialect::Creo,
        tokens: Vec::new(),
        unplaced: Vec::new(),
    }
}

/// The expression of a relation's text.
fn relation(
    parameter: &Parameter,
    text: &str,
    targets: &BTreeMap<&ParameterId, Target<'_>>,
    kind: Option<&ValueKind>,
    value: Option<&ParameterValue>,
    declared: Option<&Unit>,
) -> Expression {
    if let Some(literal) = literal(text.trim(), kind, value, declared) {
        return Expression::Neutral(Neutral(literal));
    }
    let mut tokens = tokens(text, &parameter.dependencies, targets);
    if let [ExpressionToken::Reference(reference)] = tokens.as_slice() {
        let typed = match &reference.target {
            RefTarget::Parameter(target) => targets
                .get(target)
                .is_some_and(|target| target.kind.as_ref() == kind),
            RefTarget::External { .. } => false,
        };
        if typed && !matches!(kind, None | Some(ValueKind::Native(_))) {
            return Expression::Neutral(Neutral(Node::Reference(reference.clone())));
        }
        // A source expression holds a text token (part 10).
        tokens = vec![ExpressionToken::Text(text.to_owned())];
    }
    let unplaced = parameter
        .dependencies
        .iter()
        .map(|dependency| ParameterRef {
            target: RefTarget::Parameter(dependency.clone()),
            through: None,
        })
        .filter(|reference| {
            !tokens
                .iter()
                .any(|token| matches!(token, ExpressionToken::Reference(held) if held == reference))
        })
        .collect();
    Expression::Source {
        dialect: ExpressionDialect::Creo,
        tokens,
        unplaced,
    }
}

/// A literal whose unit the file states, written in brackets or declared
/// for the relation's target, and whose value in that unit is the stored
/// value. A bare literal with no declared unit stays source text: which
/// unit Creo reads it in is under review (interim, errata H3).
fn literal(
    text: &str,
    kind: Option<&ValueKind>,
    value: Option<&ParameterValue>,
    declared: Option<&Unit>,
) -> Option<Node<ParameterRef>> {
    let Some(ParameterValue::Number(stored)) = value else {
        return None;
    };
    let quantity = quantity_of(kind)?;
    let (negative, unsigned) = match text.strip_prefix('-') {
        Some(rest) => (true, rest.trim_start()),
        None => (false, text),
    };
    let (number, written) = match unsigned.split_once('[') {
        Some((number, unit)) => (
            number.trim_end(),
            Some(creo_symbol(unit.strip_suffix(']')?)?),
        ),
        None => (unsigned, None),
    };
    let leads = number
        .bytes()
        .next()
        .is_some_and(|byte| byte.is_ascii_digit() || byte == b'.');
    let numeric = number
        .bytes()
        .all(|byte| byte.is_ascii_digit() || matches!(byte, b'.' | b'e' | b'E' | b'+' | b'-'));
    if !leads || !numeric {
        return None;
    }
    let magnitude = number.parse::<f64>().ok()?;
    let signed = if negative { -magnitude } else { magnitude };
    let unit = match written {
        Some(symbol) => single(symbol),
        None => declared?.clone(),
    };
    if self::quantity(&unit) != Some(quantity)
        || !canonical(signed, &unit).is_some_and(|canonical| agrees(canonical, stored.get()))
    {
        return None;
    }
    let node = Node::Number {
        value: NonNegativeReal::new(magnitude)?,
        unit,
    };
    Some(if negative {
        Node::Unary {
            op: UnaryOp::Negate,
            operand: Box::new(node),
        }
    } else {
        node
    })
}

fn canonical(value: f64, unit: &Unit) -> Option<f64> {
    match unit.0.as_slice() {
        [] => Some(value),
        [factor] if factor.power.get() == 1 => Some(value * canonical_factor(factor.symbol)?),
        _ => None,
    }
}

fn agrees(literal: f64, stored: f64) -> bool {
    (literal - stored).abs() <= LITERAL_AGREEMENT * literal.abs().max(stored.abs())
}

/// The relation text as tokens: each name of a parameter the decoder
/// resolved as the relation's dependency is a reference, matched without case
/// as Creo matches names; every other run is text.
fn tokens(
    text: &str,
    dependencies: &[ParameterId],
    parameters: &BTreeMap<&ParameterId, Target<'_>>,
) -> Vec<ExpressionToken<ParameterRef>> {
    let mut targets = BTreeMap::<String, Option<&ParameterId>>::new();
    for dependency in dependencies {
        if let Some(target) = parameters.get(dependency) {
            targets
                .entry(target.name.to_ascii_lowercase())
                .and_modify(|target| *target = None)
                .or_insert(Some(dependency));
        }
    }
    let mut tokens = Vec::new();
    let mut pending = String::new();
    let mut bracket = false;
    let mut rest = text;
    while let Some(ch) = rest.chars().next() {
        if ch.is_ascii_alphabetic() || ch == '_' {
            let end = rest
                .find(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
                .unwrap_or(rest.len());
            let (word, tail) = rest.split_at(end);
            let qualified = tail.starts_with(':');
            let target = (!bracket && !qualified)
                .then(|| targets.get(&word.to_ascii_lowercase()).copied().flatten())
                .flatten();
            match target {
                Some(target) => {
                    if !pending.is_empty() {
                        tokens.push(ExpressionToken::Text(std::mem::take(&mut pending)));
                    }
                    tokens.push(ExpressionToken::Reference(ParameterRef {
                        target: RefTarget::Parameter(target.clone()),
                        through: None,
                    }));
                }
                None => pending.push_str(word),
            }
            rest = tail;
            continue;
        }
        match ch {
            '[' => bracket = true,
            ']' => bracket = false,
            _ => {}
        }
        pending.push(ch);
        rest = &rest[ch.len_utf8()..];
    }
    if !pending.is_empty() {
        tokens.push(ExpressionToken::Text(pending));
    }
    tokens
}

#[cfg(test)]
mod tests;
