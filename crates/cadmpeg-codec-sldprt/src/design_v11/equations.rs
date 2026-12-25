// SPDX-License-Identifier: Apache-2.0
//! The equation manager's lines as parameter expressions (§5.12, §5.13).
//!
//! Each configuration stream `Contents/Config-N` holds a `moRelMgr_c` whose
//! relations are the lines of the equation manager (`docs/formats/sldprt.md`).
//! The active configuration's lines are read; a line `"D1@Sketch1" = …`
//! states the expression of the parameter it assigns, each quoted name it
//! reads a reference to that parameter. A line whose names all resolve and
//! whose text the neutral grammar holds is a `Neutral` tree, read by the
//! unit-blind rule of §5.13. A tree that is one reference translates exactly
//! and is stated whatever the caches hold; any other tree holds a literal, a
//! unit-blind reference or a rounding, is under Rule H1, and is stated only
//! where the document's caches agree with its evaluation. Any other line is a
//! `Source` expression of the `SolidWorks` dialect. A line on a dependency
//! cycle is stated like any other; the cycle is the document's. A
//! parameter's kind and value are the ones its dimension states; a line
//! changes its definition and comment only. A global variable that a line
//! assigns and that names no parameter is a user parameter of the scope
//! (§5.12): dimensionless, or of the quantity its literal's unit states, with
//! the literal's value where the line is one literal.

mod line;
mod stored;
mod translate;

use cadmpeg_core::bytes::find_from;
use cadmpeg_core::collections::insert_consistent;
use std::collections::{HashMap, HashSet};

use cadmpeg_core::decode::View;
use cadmpeg_core::text::NonBlankString;
use cadmpeg_ir::design::dimension::{ParameterRef, RefTarget};
use cadmpeg_ir::design::edit::{cache_value, evaluate, Value};
use cadmpeg_ir::design::expr::{
    self as expr, Expression, ExpressionDialect, ExpressionToken, Neutral, Node,
};
use cadmpeg_ir::design::feature::Feature;
use cadmpeg_ir::design::ids::{FeatureId, ParameterId};
use cadmpeg_ir::design::parameter::{
    DesignParameter, ParameterDefinition, ParameterOwner, ParameterValue,
};
use cadmpeg_ir::design::units::{Quantity, UnitSymbol, ValueKind};
use cadmpeg_ir::document::SourceMeta;
use cadmpeg_ir::ids::ProductDefinitionId;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::FiniteReal;
use cadmpeg_ir::units::Tolerances;

use self::line::{Line, Parsed, Segment};
use self::stored::Stored;
use crate::container::{configuration_index, ContainerScan};
use crate::equation;
use crate::loss::{NamedCount, SldprtLossCode};
use crate::records::FeatureHistory;

const MANAGER: &[u8] = b"\xff\xff\x01\x00\x0a\x00moRelMgr_c";
const RELATION: &[u8] = b"\xff\xff\x01\x00\x0c\x00moRelation_c";
const SIDE: &[u8] = b"\xff\xff\x01\x00\x13\x00moRelEquationSide_c";
const STRING: &[u8] = b"\xff\xfe\xff";
const AFTER_TEXT: usize = 6;
const REPEAT: u16 = 0x8000;
const SIDE_AFTER_RELATION: u16 = 2;

const MM_PER_M: f64 = 1000.0;
const STORED_RELATIVE: f64 = 1e-9;

#[derive(Debug, Default)]
pub(crate) struct Managers(Vec<Manager>);

#[derive(Debug)]
struct Manager {
    slot: usize,
    lines: Walk,
}

#[derive(Debug, PartialEq)]
struct Relation {
    text: String,
    stored: Option<Stored>,
}

#[derive(Debug, PartialEq)]
enum Walk {
    /// The relations, in stored order.
    Lines(Vec<Relation>),
    /// The list stops before its stated count.
    Stopped,
}

impl Walk {
    fn lines(&self) -> Option<&Vec<Relation>> {
        match self {
            Self::Lines(lines) => Some(lines),
            Self::Stopped => None,
        }
    }
}

pub(crate) fn managers(scan: &ContainerScan) -> Managers {
    Managers(
        scan.sections()
            .filter_map(|section| {
                let name = section.name()?;
                if !super::units::is_configuration(name) {
                    return None;
                }
                let slot = configuration_index(name)?;
                Some(Manager {
                    slot,
                    lines: walk(section.payload())?,
                })
            })
            .collect(),
    )
}

fn walk(payload: &[u8]) -> Option<Walk> {
    let at = find_from(payload, MANAGER, 0)?;
    let count_at = at + MANAGER.len();
    let Some(count) = View::u16_le_at(payload, count_at) else {
        return Some(Walk::Stopped);
    };
    let mut found = Vec::new();
    let mut cursor = count_at + 2;
    let mut token = None;
    for index in 0..count {
        let relation = if index == 0 {
            first_relation(payload, cursor)
        } else {
            later_relation(payload, cursor, &mut token)
        };
        let Some(relation) = relation else {
            return Some(Walk::Stopped);
        };
        cursor = relation.side;
        found.push(relation);
    }
    let ends = found
        .iter()
        .skip(1)
        .map(|relation| relation.start)
        .chain([payload.len()]);
    let lines = found
        .iter()
        .zip(ends)
        .map(|(relation, end)| Relation {
            stored: match line::parse(&relation.text) {
                Parsed::Line(line) => payload
                    .get(..end)
                    .and_then(|owned| stored::read(owned, relation.side, relation.form, &line)),
                Parsed::Comment | Parsed::Malformed => None,
            },
            text: relation.text.clone(),
        })
        .collect();
    Some(Walk::Lines(lines))
}

/// A relation the walk found: its text, where it opens, byte 1 of the six
/// bytes after its text, and the offset after its first side's tag.
struct Found {
    text: String,
    start: usize,
    form: u8,
    side: usize,
}

fn first_relation(payload: &[u8], from: usize) -> Option<Found> {
    let at = find_from(payload, RELATION, from)?;
    let (text, end) = counted(payload, at + RELATION.len())?;
    let (side, form) = after_text(payload, end)?;
    (payload.get(side..side.checked_add(SIDE.len())?) == Some(SIDE)).then(|| Found {
        text,
        start: at,
        form,
        side: side + SIDE.len(),
    })
}

fn later_relation(payload: &[u8], from: usize, token: &mut Option<u16>) -> Option<Found> {
    let mut at = find_from(payload, STRING, from)?;
    loop {
        let candidate = at
            .checked_sub(2)
            .and_then(|tag| View::u16_le_at(payload, tag))
            .filter(|tag| tag & REPEAT != 0 && token.is_none_or(|known| known == *tag));
        if let Some(tag) = candidate {
            if let Some((text, end)) = counted(payload, at) {
                if let Some((side, form)) = after_text(payload, end) {
                    if View::u16_le_at(payload, side) == tag.checked_add(SIDE_AFTER_RELATION) {
                        *token = Some(tag);
                        return Some(Found {
                            text,
                            start: at - 2,
                            form,
                            side: side + 2,
                        });
                    }
                }
            }
        }
        at = find_from(payload, STRING, at + 1)?;
    }
}

/// The offset after the six bytes that follow a relation's text, where bytes
/// 3 to 5 are zero, and byte 1, which tells the layout of its sides.
fn after_text(payload: &[u8], end: usize) -> Option<(usize, u8)> {
    let bytes = payload.get(end..end.checked_add(AFTER_TEXT)?)?;
    (bytes[3..] == [0, 0, 0]).then_some((end + AFTER_TEXT, bytes[1]))
}

/// The counted UTF-16LE string at `at`: `ff fe ff`, a u8 count (`ff` then a
/// u16 count), the code units. Returns the text and the offset after it.
fn counted(payload: &[u8], at: usize) -> Option<(String, usize)> {
    if payload.get(at..at.checked_add(STRING.len())?) != Some(STRING) {
        return None;
    }
    let mut cursor = at + STRING.len();
    let mut units = usize::from(*payload.get(cursor)?);
    cursor += 1;
    if units == 0xff {
        units = usize::from(View::u16_le_at(payload, cursor)?);
        cursor += 2;
    }
    let end = cursor.checked_add(units.checked_mul(2)?)?;
    let bytes = payload.get(cursor..end)?;
    let code_units = (0..units).filter_map(|unit| View::u16_le_at(bytes, unit * 2));
    let text = char::decode_utf16(code_units)
        .collect::<Result<String, _>>()
        .ok()?;
    Some((text, end))
}

pub(super) fn active_slot(
    histories: &[FeatureHistory],
    source: Option<&SourceMeta>,
) -> Option<usize> {
    let configurations = histories
        .iter()
        .flat_map(|history| &history.configurations)
        .collect::<Vec<_>>();
    let selectors = configurations
        .iter()
        .map(|configuration| {
            (
                Some(configuration.name.as_str()),
                configuration.source_index,
            )
        })
        .collect::<Vec<_>>();
    let active = crate::decode::active_configuration_position(source, &selectors)?;
    usize::try_from(configurations[active].source_index?).ok()
}

pub(super) fn stored_values(
    managers: &Managers,
    active: Option<usize>,
    features: &[Feature],
    owned: impl Fn(&FeatureId, &str) -> Option<ParameterId>,
) -> HashMap<ParameterId, f64> {
    let Ok(lines) = active_lines(managers, active) else {
        return HashMap::new();
    };
    let mut read = HashMap::<&str, Vec<f64>>::new();
    let mut assigned = HashMap::<&str, Vec<f64>>::new();
    for (line, stored) in lines.iter().flatten() {
        let Some(stored) = stored else {
            continue;
        };
        if let Some(value) = stored.assigned {
            assigned.entry(line.name.as_str()).or_default().push(value);
        }
        let names = line.segments.iter().filter_map(|segment| match segment {
            Segment::Name(name) => Some(name.as_str()),
            Segment::Text(_) => None,
        });
        for (name, value) in names.zip(&stored.reads) {
            if let Some(value) = value {
                read.entry(name).or_default().push(*value);
            }
        }
    }
    let mut by_name = HashMap::<&str, Option<&FeatureId>>::new();
    for feature in features {
        if let Some(name) = feature.name.as_deref() {
            by_name
                .entry(name)
                .and_modify(|found| *found = None)
                .or_insert(Some(&feature.id));
        }
    }
    let same = |values: &[f64]| {
        let first = *values.first()?;
        values
            .iter()
            .all(|value| value.to_bits() == first.to_bits())
            .then_some(first)
    };
    read.keys()
        .chain(assigned.keys())
        .copied()
        .collect::<HashSet<_>>()
        .into_iter()
        .filter_map(|name| {
            let value = match read.get(name) {
                Some(values) => same(values)?,
                None => same(assigned.get(name)?)?,
            };
            let (dimension, feature) = name.split_once('@')?;
            let feature = by_name.get(feature).copied().flatten()?;
            Some((owned(feature, dimension)?, value))
        })
        .collect()
}

pub(super) fn results(
    parameters: &[DesignParameter],
    manager: &HashMap<ParameterId, f64>,
    linking: &Linking<'_>,
) -> HashSet<ParameterId> {
    let Ok(lines) = active_lines(linking.managers, linking.active) else {
        return HashSet::new();
    };
    let mut parameters = parameters.to_vec();
    mint(&mut parameters, &lines, linking);
    let parameters = parameters.as_slice();
    let names = Names::new(parameters, linking.features);
    let length = ValueKind::Quantity(Quantity::LENGTH);
    lines
        .iter()
        .flatten()
        .filter_map(|(line, stored)| {
            let target = &parameters[names.resolve(&line.name)?];
            if matches!(target.definition, ParameterDefinition::Driven)
                || !may_be_length(target.kind.as_ref())
            {
                return None;
            }
            let metres = *manager.get(&target.id)?;
            let stored = stored.as_ref()?;
            let reads = line
                .segments
                .iter()
                .filter_map(|segment| match segment {
                    Segment::Name(name) => Some(names.resolve(name)),
                    Segment::Text(_) => None,
                })
                .collect::<Option<Vec<_>>>()?;
            if reads.is_empty() || reads.len() != stored.reads.len() {
                return None;
            }
            let confirmed = reads
                .iter()
                .zip(&stored.reads)
                .all(|(&read, value)| value.is_some_and(|value| stores(&parameters[read], value)));
            if !confirmed {
                return None;
            }
            let value = |target: &ValueKind| {
                let tree = translate::tree(
                    &line.expression,
                    &names,
                    &translate::Typing {
                        parameters,
                        target: Some(target),
                        length_unit: linking.length_unit,
                    },
                )?;
                match evaluated(parameters, &tree, &reads)? {
                    Value::Number { value, quantity } => Some((value.get(), quantity)),
                    _ => None,
                }
            };
            let number = ValueKind::Quantity(Quantity::REAL);
            let gives = match value(&length) {
                Some((millimetres, Quantity::LENGTH)) => millimetres / MM_PER_M,
                _ if reads.iter().all(|&read| {
                    let read = &parameters[read];
                    read.owner.is_none() && read.kind.as_ref() == Some(&number)
                }) =>
                {
                    let (number, _) = value(&number)?;
                    let (scale, _) = linking.length_unit?.canonical();
                    number * scale / MM_PER_M
                }
                _ => return None,
            };
            same_number(gives, metres).then(|| target.id.clone())
        })
        .collect()
}

fn may_be_length(kind: Option<&ValueKind>) -> bool {
    match kind {
        None | Some(ValueKind::Native(_)) => true,
        Some(ValueKind::Quantity(quantity)) => *quantity == Quantity::LENGTH,
        Some(ValueKind::Integer | ValueKind::Boolean | ValueKind::Text) => false,
    }
}

pub(super) struct Linking<'a> {
    pub(super) managers: &'a Managers,
    pub(super) scope: &'a ProductDefinitionId,
    pub(super) active: Option<usize>,
    pub(super) features: &'a [Feature],
    pub(super) length_unit: Option<UnitSymbol>,
    pub(super) tolerances: &'a Tolerances,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Unread {
    NoActiveStream,
    ManagerUnwalked,
    OtherManagerUnwalked,
    NoDesign,
    Malformed,
    AssignedTwice,
    ConfigurationsDiffer,
    NameUnresolved,
    Driven,
}

impl Unread {
    const fn reason(self) -> &'static str {
        match self {
            Self::NoActiveStream => "no stream of the active configuration holds the manager",
            Self::ManagerUnwalked => "the active configuration's manager is not read",
            Self::OtherManagerUnwalked => "another configuration's manager is not read",
            Self::NoDesign => "the part states no design",
            Self::Malformed => "the line is not a quoted name, `=`, and an expression",
            Self::AssignedTwice => "two lines assign the name",
            Self::ConfigurationsDiffer => {
                "another configuration's manager does not hold the same line"
            }
            Self::NameUnresolved => "the assigned name names no parameter",
            Self::Driven => "the assigned parameter is a reference dimension",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kept {
    NameUnresolved,
    Untranslated,
    Untested,
    Unconfirmed,
    Disagrees,
    BareReference,
}

impl Kept {
    const fn reason(self) -> &'static str {
        match self {
            Self::NameUnresolved => "a name it reads names no parameter",
            Self::Untranslated => {
                "its text is outside the neutral grammar or its kinds do not type"
            }
            Self::Untested => "the document holds no value to test its reading against",
            Self::Unconfirmed => {
                "a value it reads is not the value the equation manager stores beside it"
            }
            Self::Disagrees => {
                "its evaluation over the decoded values disagrees with the parameter's decoded \
                 value"
            }
            Self::BareReference => {
                "it is one reference to a parameter whose kind differs or is not read"
            }
        }
    }
}

pub(super) fn link(parameters: &mut Vec<DesignParameter>, linking: &Linking<'_>) -> Vec<LossNote> {
    let lines = match active_lines(linking.managers, linking.active) {
        Ok(lines) => lines,
        Err(why) => return vec![manager_unread(why)],
    };
    let mut unread = Losses::default();
    let mut kept = Losses::default();
    for minted in mint(parameters, &lines, linking) {
        let parameter = &parameters[minted];
        kept.push(
            (Kept::Untranslated, parameter.value.is_some()),
            parameter.id.as_str(),
        );
    }
    let names = Names::new(parameters, linking.features);
    for line in lines {
        let (line, stored) = match line {
            Ok(line) => line,
            Err((why, name)) => {
                unread.push(why, &name);
                continue;
            }
        };
        let Some(target) = names.resolve(&line.name) else {
            unread.push(Unread::NameUnresolved, &line.name);
            continue;
        };
        if matches!(parameters[target].definition, ParameterDefinition::Driven) {
            unread.push(Unread::Driven, &line.name);
            continue;
        }
        let reads = line
            .segments
            .iter()
            .filter_map(|segment| match segment {
                Segment::Name(name) => Some(names.resolve(name)),
                Segment::Text(_) => None,
            })
            .collect::<Vec<_>>();
        if reads.is_empty() {
            continue;
        }
        let (expression, why) =
            expression(parameters, target, &line, stored.as_ref(), &names, linking);
        if let Some(why) = why {
            let parameter = &parameters[target];
            kept.push((why, parameter.value.is_some()), parameter.id.as_str());
        }
        let parameter = &mut parameters[target];
        parameter.definition = ParameterDefinition::Expression(expression);
        if line.comment.is_some() {
            parameter.comment = line.comment;
        }
    }
    unread.notes(&kept)
}

/// Restates the expression of each parameter of `bare`, whose dimension text
/// is one reference to a parameter whose kind differs or is not read, as the
/// tree the unit-blind rule of §5.13 gives the text, where that tree types
/// and is one reference, which translates exactly, or the document's caches
/// agree with its evaluation (Rule H1). Each other parameter keeps its text
/// and its unplaced reference; the returned notes name it by reason.
pub(super) fn bare_references(
    parameters: &mut [DesignParameter],
    bare: &[ParameterId],
    features: &[Feature],
    length_unit: Option<UnitSymbol>,
    tolerances: &Tolerances,
) -> Vec<LossNote> {
    let names = Names::new(parameters, features);
    let mut kept = Losses::default();
    for id in bare {
        let Some(target) = parameters.iter().position(|parameter| parameter.id == *id) else {
            continue;
        };
        let ParameterDefinition::Expression(Expression::Source { tokens, .. }) =
            &parameters[target].definition
        else {
            continue;
        };
        let [ExpressionToken::Text(text)] = tokens.as_slice() else {
            continue;
        };
        let text = text.clone();
        match bare_tree(parameters, target, &text, &names, length_unit, tolerances) {
            Ok(tree) => {
                parameters[target].definition =
                    ParameterDefinition::Expression(Expression::Neutral(Neutral(tree)));
            }
            Err(why) => kept.push(why, parameters[target].id.as_str()),
        }
    }
    kept.by_reason
        .iter()
        .map(|(why, named)| {
            SldprtLossCode::DesignParameterReferenceAsText.note(format!(
                "{} parameters whose text is one reference to a parameter whose kind differs or \
                 is not read hold the text as one `Text` token and the reference as unplaced, \
                 because {}: {named}",
                named.count(),
                why.reason()
            ))
        })
        .collect()
}

fn bare_tree(
    parameters: &[DesignParameter],
    target: usize,
    text: &str,
    names: &Names,
    length_unit: Option<UnitSymbol>,
    tolerances: &Tolerances,
) -> Result<Node<ParameterRef>, Kept> {
    let tree = translate::tree(
        text,
        names,
        &translate::Typing {
            parameters,
            target: parameters[target].kind.as_ref(),
            length_unit,
        },
    )
    .filter(|tree| {
        expr::print(tree)
            .ok()
            .and_then(|wire| expr::read(&wire).ok())
            .as_ref()
            == Some(tree)
    })
    .ok_or(Kept::Untranslated)?;
    if matches!(&tree, Node::Reference(_)) {
        return Ok(tree);
    }
    let read = equation::quoted_name(text.trim())
        .filter(|(_, after)| after.is_empty())
        .and_then(|(name, _)| names.resolve(&name))
        .ok_or(Kept::Untranslated)?;
    match test(parameters, target, &tree, &[read], None, tolerances) {
        Test::Agrees => Ok(tree),
        Test::Untested => Err(Kept::Untested),
        Test::Unconfirmed => Err(Kept::Unconfirmed),
        Test::Disagrees => Err(Kept::Disagrees),
    }
}

pub(super) fn source_tree(
    tokens: &[ExpressionToken<ParameterRef>],
    parameters: &[DesignParameter],
    kind: Option<&ValueKind>,
    length_unit: Option<UnitSymbol>,
    by_id: &HashMap<&ParameterId, usize>,
) -> Option<Node<ParameterRef>> {
    translate::source_tree(
        tokens,
        &translate::Typing {
            parameters,
            target: kind,
            length_unit,
        },
        by_id,
    )
}

pub(super) fn without_design(managers: &Managers, active: Option<usize>) -> Vec<LossNote> {
    let Ok(lines) = active_lines(managers, active) else {
        return vec![manager_unread(Unread::NoDesign)];
    };
    let mut unread = Losses::default();
    for line in &lines {
        let name = match line {
            Ok((line, _)) => &line.name,
            Err((_, name)) => name,
        };
        unread.push(Unread::NoDesign, name);
    }
    unread.notes(&Losses::default())
}

fn manager_unread(why: Unread) -> LossNote {
    SldprtLossCode::DesignEquationUnread.note(format!(
        "The equation-manager lines are not read into parameter expressions, because {}.",
        why.reason()
    ))
}

fn evaluated_globals(lines: &[LineResult]) -> HashMap<String, f64> {
    let mut globals = HashMap::<String, Option<f64>>::new();
    for (line, stored) in lines.iter().flatten() {
        let names = line.segments.iter().filter_map(|segment| match segment {
            Segment::Name(name) => Some(name),
            Segment::Text(_) => None,
        });
        let values = stored.iter().flat_map(|stored| &stored.reads);
        for (name, value) in names.zip(values) {
            let Some(value) = value.filter(|_| !name.contains('@')) else {
                continue;
            };
            globals
                .entry(name.to_lowercase())
                .and_modify(|held| *held = held.filter(|held| same_number(*held, value)))
                .or_insert(Some(value));
        }
    }
    globals
        .into_iter()
        .filter_map(|(name, value)| Some((name, value?)))
        .collect()
}

/// Whether two stored numbers are one, within a relative 1e-9.
fn same_number(left: f64, right: f64) -> bool {
    (left - right).abs() <= STORED_RELATIVE * left.abs().max(right.abs())
}

fn constant(text: &str, value: FiniteReal, linking: &Linking<'_>) -> Option<Node<ParameterRef>> {
    let tree = translate::tree(
        text,
        &Names::new(&[], &[]),
        &translate::Typing {
            parameters: &[],
            target: Some(&ValueKind::Quantity(Quantity::REAL)),
            length_unit: linking.length_unit,
        },
    )?;
    let Value::Number { value: number, .. } = evaluated(&[], &tree, &[])? else {
        return None;
    };
    let printed = expr::print(&tree).ok()?;
    (same_number(number.get(), value.get()) && expr::read(&printed).ok().as_ref() == Some(&tree))
        .then_some(tree)
}

fn mint(
    parameters: &mut Vec<DesignParameter>,
    lines: &[LineResult],
    linking: &Linking<'_>,
) -> Vec<usize> {
    let scope = linking.scope;
    let globals = evaluated_globals(lines);
    let known = Names::new(parameters, &[]);
    let mut minted_names = HashSet::new();
    let mut textual = Vec::new();
    for (index, line) in lines.iter().enumerate() {
        let Ok((line, _)) = line else {
            continue;
        };
        if line.name.contains('@')
            || known.knows(&line.name)
            || !minted_names.insert(line.name.to_lowercase())
        {
            continue;
        }
        let Some(name) = NonBlankString::new(line.name.clone()) else {
            continue;
        };
        let id = ParameterId::compose(
            &cadmpeg_ir::identity_namespace!("sldprt", "model", "parameter"),
            cadmpeg_ir::identity_key!("equation:").then(index),
        );
        let (kind, expression, value) = match translate::literal(&line.expression) {
            Some((node, quantity, value)) => (
                ValueKind::Quantity(quantity),
                Expression::Neutral(Neutral(node)),
                FiniteReal::new(value).map(ParameterValue::Number),
            ),
            None => {
                let value = globals
                    .get(&line.name.to_lowercase())
                    .and_then(|value| FiniteReal::new(*value));
                let reads_none = !line
                    .segments
                    .iter()
                    .any(|segment| matches!(segment, Segment::Name(_)));
                let tree = value
                    .filter(|_| reads_none)
                    .and_then(|value| constant(&line.expression, value, linking));
                if reads_none && tree.is_none() {
                    textual.push(parameters.len());
                }
                (
                    ValueKind::Quantity(Quantity::REAL),
                    tree.map_or_else(
                        || {
                            Expression::source(
                                ExpressionDialect::SolidWorks,
                                &line.expression,
                                [],
                                [],
                            )
                        },
                        |tree| Expression::Neutral(Neutral(tree)),
                    ),
                    value.map(ParameterValue::Number),
                )
            }
        };
        parameters.push(DesignParameter {
            id,
            scope: scope.clone(),
            owner: None,
            position: None,
            name: Some(name),
            kind: Some(kind),
            unit: None,
            definition: ParameterDefinition::Expression(expression),
            value,
            display: None,
            tolerance: None,
            decimals: None,
            comment: line.comment.clone(),
            native_options: cadmpeg_ir::design::options::NativeOptions::new(),
            source_settings: cadmpeg_ir::design::options::NativeOptions::new(),
            native_ref: None,
        });
    }
    textual
}

type LineResult = Result<(Line, Option<Stored>), (Unread, String)>;

fn active_lines(managers: &Managers, active: Option<usize>) -> Result<Vec<LineResult>, Unread> {
    let managers = &managers.0;
    let holds_lines =
        |manager: &&Manager| manager.lines.lines().is_none_or(|lines| !lines.is_empty());
    if !managers.iter().any(|manager| holds_lines(&manager)) {
        return Ok(Vec::new());
    }
    let active = if managers.len() == 1 {
        &managers[0]
    } else {
        let mut matching = managers
            .iter()
            .filter(|manager| Some(manager.slot) == active);
        match (matching.next(), matching.next()) {
            (Some(manager), None) => manager,
            _ => return Err(Unread::NoActiveStream),
        }
    };
    let Some(relations) = active.lines.lines() else {
        return Err(Unread::ManagerUnwalked);
    };
    let others = managers
        .iter()
        .filter(|manager| !std::ptr::eq(*manager, active))
        .filter(holds_lines)
        .map(|manager| {
            manager.lines.lines().map(|lines| {
                lines
                    .iter()
                    .filter_map(|relation| match line::parse(&relation.text) {
                        Parsed::Line(line) => Some(line),
                        Parsed::Comment | Parsed::Malformed => None,
                    })
                    .collect::<Vec<_>>()
            })
        })
        .collect::<Vec<_>>();
    let parsed = relations
        .iter()
        .filter_map(|relation| match line::parse(&relation.text) {
            Parsed::Comment => None,
            Parsed::Line(line) => Some(Ok((line, relation.stored.clone()))),
            Parsed::Malformed => Some(Err((Unread::Malformed, relation.text.trim().to_owned()))),
        })
        .collect::<Vec<_>>();
    let mut assigned = HashMap::<&str, usize>::new();
    for (line, _) in parsed.iter().flatten() {
        *assigned.entry(line.name.as_str()).or_default() += 1;
    }
    let twice = assigned
        .iter()
        .filter(|(_, count)| **count > 1)
        .map(|(name, _)| (*name).to_owned())
        .collect::<HashSet<_>>();
    Ok(parsed
        .into_iter()
        .map(|line| {
            let (line, stored) = line?;
            if twice.contains(&line.name) {
                return Err((Unread::AssignedTwice, line.name));
            }
            if others.iter().any(Option::is_none) {
                return Err((Unread::OtherManagerUnwalked, line.name));
            }
            let confirmed = others.iter().flatten().all(|lines| {
                let mut same = lines.iter().filter(|other| other.name == line.name);
                matches!(
                    (same.next(), same.next()),
                    (Some(other), None) if other.expression == line.expression
                )
            });
            if confirmed {
                Ok((line, stored))
            } else {
                Err((Unread::ConfigurationsDiffer, line.name))
            }
        })
        .collect())
}

fn expression(
    parameters: &[DesignParameter],
    target: usize,
    line: &Line,
    stored: Option<&Stored>,
    names: &Names,
    linking: &Linking<'_>,
) -> (Expression, Option<Kept>) {
    let resolved = line
        .segments
        .iter()
        .map(|segment| match segment {
            Segment::Name(name) => names.resolve(name).map(Some),
            Segment::Text(_) => Some(None),
        })
        .collect::<Option<Vec<_>>>();
    let Some(resolved) = resolved else {
        return (source(parameters, line, names), Some(Kept::NameUnresolved));
    };
    let reads = resolved.iter().flatten().copied().collect::<Vec<_>>();
    let tree = translate::tree(
        &line.expression,
        names,
        &translate::Typing {
            parameters,
            target: parameters[target].kind.as_ref(),
            length_unit: linking.length_unit,
        },
    );
    let tree = tree.filter(|tree| {
        expr::print(tree)
            .ok()
            .and_then(|wire| expr::read(&wire).ok())
            .as_ref()
            == Some(tree)
    });
    let Some(tree) = tree else {
        let why = if matches!(line.segments.as_slice(), [Segment::Name(_)]) {
            Kept::BareReference
        } else {
            Kept::Untranslated
        };
        return (source(parameters, line, names), Some(why));
    };
    if matches!(&tree, Node::Reference(_)) {
        return (Expression::Neutral(Neutral(tree)), None);
    }
    match test(
        parameters,
        target,
        &tree,
        &reads,
        stored,
        linking.tolerances,
    ) {
        Test::Agrees => (Expression::Neutral(Neutral(tree)), None),
        Test::Untested => (source(parameters, line, names), Some(Kept::Untested)),
        Test::Unconfirmed => (source(parameters, line, names), Some(Kept::Unconfirmed)),
        Test::Disagrees => (source(parameters, line, names), Some(Kept::Disagrees)),
    }
}

fn source(parameters: &[DesignParameter], line: &Line, names: &Names) -> Expression {
    let mut text = String::new();
    let mut placed = Vec::new();
    for segment in &line.segments {
        match segment {
            Segment::Name(name) => {
                let start = text.len();
                text.push_str(&equation::quoted(name));
                if let Some(index) = names.resolve(name) {
                    placed.push((start..text.len(), reference(&parameters[index])));
                }
            }
            Segment::Text(part) => text.push_str(part),
        }
    }
    Expression::source(ExpressionDialect::SolidWorks, &text, placed, [])
}

fn reference(parameter: &DesignParameter) -> ParameterRef {
    ParameterRef {
        target: RefTarget::Parameter(parameter.id.clone()),
        through: None,
    }
}

enum Test {
    Agrees,
    Disagrees,
    /// The parameter or a parameter the tree reads has no cache.
    Untested,
    /// A parameter the tree reads has a cache other than the value the
    /// manager stores beside its name.
    Unconfirmed,
}

fn test(
    parameters: &[DesignParameter],
    target: usize,
    tree: &Node<ParameterRef>,
    reads: &[usize],
    stored: Option<&Stored>,
    tolerances: &Tolerances,
) -> Test {
    let Some(target_cache) = cached(&parameters[target]) else {
        return Test::Untested;
    };
    if reads
        .iter()
        .any(|&read| cached(&parameters[read]).is_none())
    {
        return Test::Untested;
    }
    if stored.is_some_and(|stored| {
        reads
            .iter()
            .zip(&stored.reads)
            .any(|(&read, value)| value.is_some_and(|value| !stores(&parameters[read], value)))
    }) {
        return Test::Unconfirmed;
    }
    match evaluated(parameters, tree, reads) {
        Some(evaluated) if evaluated.agrees(&target_cache, tolerances, false) => Test::Agrees,
        Some(_) | None => Test::Disagrees,
    }
}

fn evaluated(
    parameters: &[DesignParameter],
    tree: &Node<ParameterRef>,
    reads: &[usize],
) -> Option<Value> {
    let by_id = reads
        .iter()
        .map(|&read| (parameters[read].id.as_str(), read))
        .collect::<HashMap<_, _>>();
    let mut value_of = |reference: &ParameterRef| match &reference.target {
        RefTarget::Parameter(id) => by_id
            .get(id.as_str())
            .and_then(|&read| cached(&parameters[read])),
        RefTarget::External { .. } => None,
    };
    evaluate(tree, &mut value_of).ok()
}

/// Whether the manager's stored `value` (metres, radians, or a count) is the
/// cache of `parameter`, within a relative 1e-9.
fn stores(parameter: &DesignParameter, value: f64) -> bool {
    let Some(Value::Number {
        value: cache,
        quantity,
    }) = cached(parameter)
    else {
        return false;
    };
    let cache = cache.get();
    let cache = match quantity {
        Quantity::LENGTH => cache / MM_PER_M,
        Quantity::ANGLE | Quantity::REAL => cache,
        _ => return false,
    };
    same_number(cache, value)
}

fn cached(parameter: &DesignParameter) -> Option<Value> {
    cache_value(parameter.kind.as_ref()?, parameter.value.as_ref()?)
}

pub(super) struct Names {
    exact: HashMap<String, Option<usize>>,
    folded: HashMap<String, Option<usize>>,
}

impl Names {
    fn new(parameters: &[DesignParameter], features: &[Feature]) -> Self {
        let feature_names = features
            .iter()
            .filter_map(|feature| Some((feature.id.as_str(), feature.name.as_deref()?)))
            .collect::<HashMap<_, _>>();
        let mut names = Self {
            exact: HashMap::new(),
            folded: HashMap::new(),
        };
        for (position, parameter) in parameters.iter().enumerate() {
            let Some(name) = parameter.name.as_ref() else {
                continue;
            };
            let key = match &parameter.owner {
                None => name.as_str().to_owned(),
                Some(ParameterOwner::Feature(feature)) => {
                    let Some(feature) = feature_names.get(feature.as_str()) else {
                        continue;
                    };
                    format!("{}@{feature}", name.as_str())
                }
                Some(ParameterOwner::Container(_) | ParameterOwner::Attribute(_)) => continue,
            };
            insert_consistent(&mut names.folded, key.to_lowercase(), position);
            insert_consistent(&mut names.exact, key, position);
        }
        names
    }

    fn knows(&self, name: &str) -> bool {
        self.folded.contains_key(&name.to_lowercase())
    }

    pub(super) fn resolve(&self, name: &str) -> Option<usize> {
        match self.exact.get(name) {
            Some(found) => *found,
            None => self.folded.get(&name.to_lowercase()).copied().flatten(),
        }
    }
}

struct Losses<W> {
    by_reason: Vec<(W, NamedCount)>,
}

impl<W> Default for Losses<W> {
    fn default() -> Self {
        Self {
            by_reason: Vec::new(),
        }
    }
}

impl<W: Copy + PartialEq> Losses<W> {
    fn push(&mut self, why: W, name: &str) {
        match self.by_reason.iter_mut().find(|(reason, _)| *reason == why) {
            Some((_, named)) => named.push(name),
            None => {
                let mut named = NamedCount::default();
                named.push(name);
                self.by_reason.push((why, named));
            }
        }
    }
}

impl Losses<Unread> {
    fn notes(&self, kept: &Losses<(Kept, bool)>) -> Vec<LossNote> {
        let mut notes = Vec::new();
        for (why, named) in &self.by_reason {
            notes.push(SldprtLossCode::DesignEquationUnread.note(format!(
                "{} equation-manager lines are not read into parameter expressions, because {}: \
                 {named}",
                named.count(),
                why.reason()
            )));
        }
        for ((why, valued), named) in &kept.by_reason {
            let value = if *valued {
                "a writer of another format writes their cached value"
            } else {
                "they hold no cached value for a writer of another format to write"
            };
            notes.push(SldprtLossCode::DesignEquationSource.note(format!(
                "{} parameters keep their equation as SolidWorks source text, because {}; \
                 {value}: {named}",
                named.count(),
                why.reason()
            )));
        }
        notes
    }
}

#[cfg(test)]
mod tests;
