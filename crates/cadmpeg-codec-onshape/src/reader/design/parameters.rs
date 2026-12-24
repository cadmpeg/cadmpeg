// SPDX-License-Identifier: Apache-2.0
//! The design parameters of a Part Studio (§5.12, §5.13).
//!
//! Each model parameter is a design parameter under its own id: a variable
//! is a user parameter of the scope, and a feature's or a sketch's dimension
//! is owned by that feature. The reader admits only expressions of numbers
//! in a length or angle unit, variables, `+ - * /`, unary minus, and
//! parentheses, each with its arithmetic meaning, so every admitted
//! expression is a neutral tree (§5.13).

use std::collections::BTreeMap;
use std::num::NonZeroI8;

use super::{expression, Sources};
use crate::reader::expression::Definition;
use crate::reader::features;
use crate::reader::parameter::{self, Kind, Parameter, Row, VariableReferenceScope};

use cadmpeg_core::convert::truncate_f64_to_i64;
use cadmpeg_core::text::NonBlankString;
use cadmpeg_ir::design::dimension::{Dimension, ParameterRef, RefTarget};
use cadmpeg_ir::design::expr::{
    AddOp, Expression, ExpressionDialect, ExpressionToken, MulOp, Neutral, Node, UnaryOp,
};
use cadmpeg_ir::design::ids::ParameterId;
use cadmpeg_ir::design::options::NativeOption;
use cadmpeg_ir::design::parameter::{
    DesignParameter, ParameterDefinition, ParameterOwner, ParameterValue,
};
use cadmpeg_ir::design::units::{Quantity, Unit, UnitFactor, UnitSymbol, ValueKind};
use cadmpeg_ir::ids::ProductDefinitionId;
use cadmpeg_ir::scalar::{FiniteReal, NonNegativeReal};

/// The design parameter of each quantity of `parameters` and of the
/// features, in the scope `scope`, and the ids of those whose expression
/// stays source text.
pub(super) fn project(
    parameters: &[Parameter],
    scope: &ProductDefinitionId,
    sources: &Sources<'_>,
) -> (Vec<DesignParameter>, Vec<ParameterId>) {
    let assignments: Vec<Parameter> = sources
        .features
        .iter()
        .filter_map(|source| assignment(source, parameters))
        .collect();
    let (variables, barriers) = variables(sources, parameters, &assignments);
    let position = positions(sources);
    let mut texts = Vec::new();
    let projected = parameters
        .iter()
        .chain(
            sources
                .features
                .iter()
                .flat_map(|source| &source.parameters),
        )
        .chain(&assignments)
        .map(|parameter| {
            let feature = parameter.row.timeline;
            let resolve = |name: &str| {
                let bindings = variables.get(name)?;
                let end = bindings.partition_point(|(at, _)| *at < feature);
                let (at, binding) = bindings.get(end.checked_sub(1)?)?;
                if barriers
                    .iter()
                    .any(|barrier| at < barrier && *barrier < feature)
                {
                    return None;
                }
                *binding
            };
            let projected = project_one(parameter, position(parameter), scope, &resolve);
            if matches!(
                projected.definition,
                ParameterDefinition::Expression(Expression::Source { .. })
            ) {
                texts.push(projected.id.clone());
            }
            projected
        })
        .collect();
    (projected, texts)
}

/// Whether a feature assigns `parameter` as a variable of the scope.
fn assigned(parameter: &Parameter) -> bool {
    parameter.owner.is_none() && parameter.row.timeline.is_some()
}

/// The place of each parameter in its owner's list, or in the scope's.
///
/// The captured variable table is the list of the scope's variables. It also
/// holds the variables that features assign, so such a variable takes its row
/// there. Without a table the assignments are the list, in feature order.
fn positions<'a>(sources: &'a Sources<'_>) -> impl Fn(&Parameter) -> Option<usize> + 'a {
    let mut uses: BTreeMap<&str, usize> = BTreeMap::new();
    for source in sources.features.iter().filter(|source| {
        source.kind() == Some("assignVariable")
            && super::super::suppression(source.record) == Ok(false)
    }) {
        if let Some(name) = source.tag("name") {
            *uses.entry(name).or_default() += 1;
        }
    }
    move |parameter| {
        if sources.variable_rows.is_empty() || !assigned(parameter) {
            return Some(parameter.row.index);
        }
        // The table has one row for a name that two features assign.
        (uses.get(parameter.name.as_str()) == Some(&1))
            .then(|| sources.variable_rows.get(&parameter.name).copied())
            .flatten()
    }
}

/// The variable an assignment states whose value the reader does not admit.
fn assignment(source: &super::Source<'_>, parameters: &[Parameter]) -> Option<Parameter> {
    if source.kind() != Some("assignVariable")
        || super::super::suppression(source.record) != Ok(false)
        || source.tag("mode").is_some_and(|mode| mode != "ASSIGNED")
    {
        return None;
    }
    let native = source
        .record
        .get("featureId")?
        .as_str()
        .filter(|native| !native.trim().is_empty())?;
    let id = parameter::mint(native).ok()?;
    if parameters.iter().any(|parameter| parameter.id == id) {
        return None;
    }
    let name = source.tag("name").filter(|name| !name.trim().is_empty())?;
    let (key, dimension) = match source.tag("variableType")? {
        "LENGTH" => ("lengthValue", expression::Dimension::Length),
        "ANGLE" => ("angleValue", expression::Dimension::Angle),
        "NUMBER" => ("numberValue", expression::Dimension::Scalar),
        _ => return None,
    };
    let row = features::parameter(source.record, key).ok()?;
    Some(Parameter {
        id,
        owner: Some(parameter::owner(native).ok()?),
        name: name.to_owned(),
        dimension,
        value: None,
        definition: Definition {
            expression: row.get("expression")?.as_str()?.to_owned(),
            dependencies: Vec::new(),
        },
        kind: Kind::Variable {
            display_unit: None,
            description: source.tag("description").map(str::to_owned),
            active: true,
            reference: None,
        },
        row: Row::new(row, dimension, source.ordinal, source.ordinal),
    })
}

/// The design parameter of `parameter`, whose expression names variables that
/// `resolve` gives.
pub(super) fn project_one<'a>(
    parameter: &Parameter,
    position: Option<usize>,
    scope: &ProductDefinitionId,
    resolve: &impl Fn(&str) -> Option<Variable<'a>>,
) -> DesignParameter {
    let row = &parameter.row;
    let stated = row.expression.as_deref();
    let text = stated.unwrap_or(&parameter.definition.expression);
    let tree = neutral(text, parameter.dimension, resolve);
    let unit = row
        .units
        .as_deref()
        .and_then(expression::unit)
        .and_then(|(_, _, canonical)| symbol(canonical))
        .and_then(unit)
        .or_else(|| tree.as_ref().and_then(declared));
    let (quantity, units): (_, &[UnitSymbol]) = match parameter.dimension {
        expression::Dimension::Length => (
            Quantity::LENGTH,
            &[
                UnitSymbol::Mm,
                UnitSymbol::Cm,
                UnitSymbol::M,
                UnitSymbol::In,
                UnitSymbol::Ft,
            ],
        ),
        expression::Dimension::Angle => (Quantity::ANGLE, &[UnitSymbol::Rad, UnitSymbol::Deg]),
        expression::Dimension::Scalar | expression::Dimension::Count => (Quantity::REAL, &[]),
    };
    let option = |value: &str| {
        NonBlankString::new(value).map(|value| NativeOption::Text(Dimension::Literal(value)))
    };
    let (role, display_unit, comment, reference) = match &parameter.kind {
        Kind::Variable {
            display_unit,
            description,
            reference,
            ..
        } => (
            None,
            display_unit.as_deref(),
            description.clone(),
            reference.as_ref(),
        ),
        Kind::Quantity(role) => (Some(*role), None, None, None),
        Kind::SketchDimension => (None, None, None, None),
    };
    let definition_expr = if let Some(ext_def) = reference.and_then(|r| r.definition.as_ref()) {
        if let Some(ext_name) = reference.and_then(|r| NonBlankString::new(r.source_name.clone())) {
            Expression::Neutral(Neutral(Node::Reference(ParameterRef {
                target: RefTarget::External {
                    definition: ext_def.clone(),
                    name: ext_name,
                },
                through: None,
            })))
        } else {
            match tree {
                Some(tree) => Expression::Neutral(Neutral(tree)),
                None => source(parameter, text),
            }
        }
    } else {
        match tree {
            Some(tree) => Expression::Neutral(Neutral(tree)),
            None => source(parameter, text),
        }
    };
    let mut source_settings: BTreeMap<cadmpeg_ir::design::names::CodecName, NativeOption> =
        display_unit
            .and_then(option)
            .map(|unit| (cadmpeg_ir::codec_name!("onshape:display_unit"), unit))
            .into_iter()
            .chain(
                stated
                    .and_then(option)
                    .map(|text| (cadmpeg_ir::codec_name!("onshape:source_expression"), text)),
            )
            .collect();
    if let Some(ref_info) = reference {
        let scope_label = match ref_info.scope {
            VariableReferenceScope::LocalTable => "local",
            VariableReferenceScope::SameDocument => "same_document",
            VariableReferenceScope::External => "external",
        };
        if let Some(opt) = option(scope_label) {
            source_settings.insert(cadmpeg_ir::codec_name!("onshape:reference_scope"), opt);
        }
        if let Some(doc) = &ref_info.document_id {
            if let Some(opt) = option(doc) {
                source_settings.insert(cadmpeg_ir::codec_name!("onshape:reference_document"), opt);
            }
        }
        if let Some(ver) = &ref_info.version_id {
            if let Some(opt) = option(ver) {
                source_settings.insert(cadmpeg_ir::codec_name!("onshape:reference_version"), opt);
            }
        }
        let elem = ref_info.element_id.as_deref().unwrap_or("self");
        if let Some(opt) = option(elem) {
            source_settings.insert(cadmpeg_ir::codec_name!("onshape:reference_element"), opt);
        }
        if let Some(opt) = option(&ref_info.source_name) {
            source_settings.insert(cadmpeg_ir::codec_name!("onshape:source_variable"), opt);
        }
    }
    DesignParameter {
        id: parameter.id.clone(),
        scope: scope.clone(),
        owner: parameter.owner.clone().map(ParameterOwner::Feature),
        position: position.and_then(|index| u32::try_from(index).ok()),
        name: NonBlankString::new(parameter.name.clone()),
        unit: unit.filter(|unit| {
            unit.0
                .first()
                .is_some_and(|factor| units.contains(&factor.symbol))
        }),
        kind: Some(if parameter.dimension == expression::Dimension::Count {
            ValueKind::Integer
        } else {
            ValueKind::Quantity(quantity)
        }),
        definition: ParameterDefinition::Expression(definition_expr),
        value: row.value.and_then(|value| {
            if parameter.dimension == expression::Dimension::Count {
                (value.fract() == 0.0)
                    .then(|| truncate_f64_to_i64(value))
                    .flatten()
                    .map(ParameterValue::Integer)
            } else {
                FiniteReal::new(value).map(ParameterValue::Number)
            }
        }),
        display: None,
        tolerance: None,
        decimals: None,
        comment,
        native_options: role
            .and_then(option)
            .map(|role| (cadmpeg_ir::codec_name!("onshape:source_kind"), role))
            .into_iter()
            .collect(),
        source_settings,
        native_ref: None,
    }
}

type Variable<'a> = (&'a ParameterId, expression::Dimension);
type Bindings<'a> = BTreeMap<&'a str, Vec<(Option<usize>, Option<Variable<'a>>)>>;

fn variables<'a>(
    sources: &'a Sources<'_>,
    parameters: &'a [Parameter],
    assignments: &'a [Parameter],
) -> (Bindings<'a>, Vec<Option<usize>>) {
    let mut bindings = Bindings::new();
    let mut barriers = Vec::new();
    let mut by_feature: BTreeMap<usize, &'a Parameter> = BTreeMap::new();
    for parameter in parameters.iter().filter(|p| p.is_active_variable()) {
        if parameter.row.timeline.is_some() {
            by_feature.insert(parameter.row.feature, parameter);
        }
        bindings.entry(parameter.name.as_str()).or_default().push((
            parameter.row.timeline,
            Some((&parameter.id, parameter.dimension)),
        ));
    }
    for assignment in assignments {
        by_feature.insert(assignment.row.feature, assignment);
        bindings.entry(assignment.name.as_str()).or_default().push((
            assignment.row.timeline,
            Some((&assignment.id, assignment.dimension)),
        ));
    }
    let records = sources
        .features
        .iter()
        .filter(|source| source.kind() == Some("assignVariable"))
        .map(|source| (source.ordinal, source.record))
        .chain(sources.unidentified.iter().copied());
    for (ordinal, record) in records {
        if super::super::suppression(record) != Ok(false) {
            continue;
        }
        let Some(name) = features::value(record, "name").filter(|name| !name.trim().is_empty())
        else {
            barriers.push(Some(ordinal));
            continue;
        };
        if !by_feature.contains_key(&ordinal) {
            bindings
                .entry(name)
                .or_default()
                .push((Some(ordinal), None));
        }
    }
    for (name, entries) in &mut bindings {
        if let Some(&ambig_at) = sources.ambiguous_variables.get(*name) {
            entries.push((ambig_at, None));
        }
        entries.sort_unstable_by_key(|(timeline, _)| *timeline);
    }
    (bindings, barriers)
}

fn symbol(unit: &str) -> Option<UnitSymbol> {
    Some(match unit {
        "mm" => UnitSymbol::Mm,
        "cm" => UnitSymbol::Cm,
        "m" => UnitSymbol::M,
        "in" => UnitSymbol::In,
        "ft" => UnitSymbol::Ft,
        "rad" => UnitSymbol::Rad,
        "deg" => UnitSymbol::Deg,
        _ => return None,
    })
}

/// The unit every literal of `tree` states, where its literals state one
/// unit.
fn declared(tree: &Node<ParameterRef>) -> Option<Unit> {
    fn literals<'n>(node: &'n Node<ParameterRef>, units: &mut Vec<&'n Unit>) {
        match node {
            Node::Number { unit, .. } if !unit.0.is_empty() => units.push(unit),
            Node::Unary { operand, .. } => literals(operand, units),
            Node::Sum { first, rest } => {
                literals(first, units);
                for (_, node) in rest {
                    literals(node, units);
                }
            }
            Node::Product { first, rest } => {
                literals(first, units);
                for (_, node) in rest {
                    literals(node, units);
                }
            }
            _ => {}
        }
    }
    let mut units = Vec::new();
    literals(tree, &mut units);
    let (first, rest) = units.split_first()?;
    rest.iter()
        .all(|unit| unit == first)
        .then(|| (*first).clone())
}

/// The source text `text` of `parameter`, with each variable it reads a
/// reference.
fn source(parameter: &Parameter, text: &str) -> Expression {
    let mut tokens = vec![ExpressionToken::Text(text.to_owned())];
    tokens.extend(parameter.definition.dependencies.iter().map(|id| {
        ExpressionToken::Reference(ParameterRef {
            target: RefTarget::Parameter(id.clone()),
            through: None,
        })
    }));
    Expression::Source {
        dialect: ExpressionDialect::Native(cadmpeg_core::nonblank_const!("onshape")),
        tokens,
        unplaced: Vec::new(),
    }
}

pub(super) fn unit(symbol: UnitSymbol) -> Option<Unit> {
    NonZeroI8::new(1).map(|power| Unit(vec![UnitFactor { symbol, power }]))
}

// resource-cap: MAX_DEPTH = 2
const MAX_DEPTH: usize = 64;

/// Translate the syntax and dimensions of a quantity independently of its evaluation.
fn neutral<'a>(
    text: &str,
    expected: expression::Dimension,
    resolve: &impl Fn(&str) -> Option<Variable<'a>>,
) -> Option<Node<ParameterRef>> {
    let mut parser = Parser {
        rest: text,
        resolve,
        nodes: 0,
    };
    let (tree, dimension) = parser.sum(0)?;
    (dimension.expression_dimension() == expected.expression_dimension()
        && parser.rest.trim().is_empty())
    .then_some(tree)
}

type Term = (Node<ParameterRef>, expression::Dimension);

struct Parser<'t, 'r, R> {
    rest: &'t str,
    resolve: &'r R,
    nodes: usize,
}

impl<'a, 't, R: Fn(&str) -> Option<Variable<'a>>> Parser<'t, '_, R> {
    fn take(&mut self, prefix: &str) -> bool {
        self.rest = self.rest.trim_start();
        match self.rest.strip_prefix(prefix) {
            Some(rest) => {
                self.rest = rest;
                true
            }
            None => false,
        }
    }

    fn variable_name(&mut self) -> Option<&'t str> {
        self.rest = self.rest.trim_start();
        let segment = |text: &str| -> Option<usize> {
            let mut chars = text.char_indices();
            let (_, first) = chars.next()?;
            if !(first.is_ascii_alphabetic() || first == '_') {
                return None;
            }
            let end = text
                .char_indices()
                .find(|(index, c)| {
                    !(c.is_ascii_alphabetic() || *c == '_' || (*index > 0 && c.is_ascii_digit()))
                })
                .map_or(text.len(), |(index, _)| index);
            (end > 0).then_some(end)
        };
        let first_len = segment(self.rest)?;
        let mut total = first_len;
        if let Some(after_dot) = self.rest[total..].strip_prefix('.') {
            if let Some(second_len) = segment(after_dot) {
                total += 1 + second_len;
            }
        }
        let (name, rest) = self.rest.split_at(total);
        self.rest = rest;
        Some(name)
    }

    fn word(&mut self) -> Option<&'t str> {
        self.rest = self.rest.trim_start();
        let end = self
            .rest
            .char_indices()
            .find(|(index, c)| {
                !(c.is_ascii_alphabetic() || *c == '_' || (*index > 0 && c.is_ascii_digit()))
            })
            .map_or(self.rest.len(), |(index, _)| index);
        if end == 0 {
            return None;
        }
        let (word, rest) = self.rest.split_at(end);
        self.rest = rest;
        Some(word)
    }

    fn sum(&mut self, depth: usize) -> Option<Term> {
        let (mut node, dimension) = self.product(depth)?;
        loop {
            let op = if self.take("+") {
                AddOp::Add
            } else if self.take("-") {
                AddOp::Subtract
            } else {
                return Some((node, dimension));
            };
            let (next, actual) = self.product(depth)?;
            if actual != dimension {
                return None;
            }
            node = Node::add(node, op, next);
        }
    }

    fn product(&mut self, depth: usize) -> Option<Term> {
        use expression::Dimension::Scalar;
        let (mut node, mut dimension) = self.atom(depth)?;
        loop {
            let op = if self.take("*") {
                MulOp::Multiply
            } else if self.take("/") {
                MulOp::Divide
            } else {
                return Some((node, dimension));
            };
            let (next, actual) = self.atom(depth)?;
            dimension = match (op, dimension, actual) {
                (MulOp::Multiply, Scalar, other) | (_, other, Scalar) => other,
                (MulOp::Divide, a, b) if a == b => Scalar,
                _ => return None,
            };
            node = Node::mul(node, op, next);
        }
    }

    fn atom(&mut self, depth: usize) -> Option<Term> {
        self.nodes += 1;
        if depth > MAX_DEPTH || self.nodes > super::super::ROWS {
            return None;
        }
        if self.take("+") {
            return self.atom(depth + 1);
        }
        if self.take("-") {
            let (operand, dimension) = self.atom(depth + 1)?;
            return Some((
                Node::Unary {
                    op: UnaryOp::Negate,
                    operand: Box::new(operand),
                },
                dimension,
            ));
        }
        if self.take("(") {
            let term = self.sum(depth + 1)?;
            return self.take(")").then_some(term);
        }
        if self.take("#") {
            let (id, dimension) = (self.resolve)(self.variable_name()?)?;
            return Some((
                Node::Reference(ParameterRef {
                    target: RefTarget::Parameter(id.clone()),
                    through: None,
                }),
                dimension.expression_dimension(),
            ));
        }
        if self
            .rest
            .starts_with(|c: char| c.is_ascii_digit() || c == '.')
        {
            return self.number();
        }
        let (_, dimension, canonical) = expression::unit(self.word()?)?;
        Some((
            Node::Number {
                value: NonNegativeReal::new(1.0)?,
                unit: unit(symbol(canonical)?)?,
            },
            dimension,
        ))
    }

    fn number(&mut self) -> Option<Term> {
        self.rest = self.rest.trim_start();
        let bytes = self.rest.as_bytes();
        let mut end = 0;
        while end < bytes.len() && (bytes[end].is_ascii_digit() || bytes[end] == b'.') {
            end += 1;
        }
        if end < bytes.len() && matches!(bytes[end], b'e' | b'E') {
            end += 1;
            if end < bytes.len() && matches!(bytes[end], b'+' | b'-') {
                end += 1;
            }
            while end < bytes.len() && bytes[end].is_ascii_digit() {
                end += 1;
            }
        }
        let (digits, rest) = self.rest.split_at(end);
        self.rest = rest;
        let value = NonNegativeReal::new(digits.parse::<f64>().ok()?)?;
        let (unit, dimension) = if self
            .rest
            .trim_start()
            .starts_with(|c: char| c.is_ascii_alphabetic())
        {
            let (_, dimension, canonical) = expression::unit(self.word()?)?;
            (unit(symbol(canonical)?)?, dimension)
        } else {
            (Unit(Vec::new()), expression::Dimension::Scalar)
        };
        Some((Node::Number { value, unit }, dimension))
    }
}

/// Whether `text`, an expression without variables, measures `dimension`.
pub(in crate::reader) fn measures(text: &str, dimension: expression::Dimension) -> bool {
    neutral(text, dimension, &|_| None).is_some()
}

#[cfg(test)]
mod tests;
