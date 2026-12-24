// SPDX-License-Identifier: Apache-2.0
//! The `Keywords` text of an edited parameter expression.

use cadmpeg_ir::design::dimension::{ParameterRef, RefTarget};
use cadmpeg_ir::design::expr::{Expression, ExpressionDialect, ExpressionToken, Neutral, Node};
use cadmpeg_ir::design::ids::ParameterId;
use cadmpeg_ir::design::parameter::{
    DesignParameter, ParameterDefinition, ParameterOwner, ParameterValue,
};
use cadmpeg_ir::design::units::Unit;
use cadmpeg_ir::document::Design;

use super::{Patcher, Unwritable};
use crate::design_v11::parameters::LITERAL_UNITS;
use crate::history::literals::{dimension_display, parse_parameter_literal};
use crate::history::parameters::expression_identifier_tokens;

/// The text of an edited expression, before the value it has is known.
#[derive(Debug, Clone)]
pub(super) enum Text {
    /// A literal in the unit the edit states.
    Literal(String),
    /// Source text.
    Source(String),
}

impl Patcher<'_> {
    /// The text that states `expression` in place of `stored`, the text the
    /// record of `parameter` holds.
    pub(super) fn expression_text(
        &self,
        parameter: &DesignParameter,
        expression: &Expression,
        stored: &str,
    ) -> Result<Text, Unwritable> {
        let spell = |reference: &ParameterRef| self.reference_text(parameter, reference);
        match expression {
            Expression::Neutral(Neutral(node)) => {
                if let Some((value, unit)) = node.as_literal() {
                    return literal_text(value, unit, stored)
                        .map(Text::Literal)
                        .ok_or_else(|| "SolidWorks text has no literal in its unit".into());
                }
                match node {
                    Node::Boolean(flag) => Ok(Text::Source(flag.to_string())),
                    Node::Reference(reference) => Ok(Text::Source(spell(reference)?)),
                    _ => Err(
                        "it is a neutral expression other than a literal or one reference".into(),
                    ),
                }
            }
            Expression::Source {
                dialect: ExpressionDialect::SolidWorks,
                tokens,
                unplaced,
            } => {
                // A text that is one reference states it as unplaced.
                if let ([ExpressionToken::Text(name)], [reference]) =
                    (tokens.as_slice(), unplaced.as_slice())
                {
                    if is_one_name(name) {
                        return spell(reference).map(Text::Source);
                    }
                }
                if tokens.is_empty() || !unplaced.is_empty() {
                    return Err("it is source text that is not read, or not read whole".into());
                }
                let mut text = String::new();
                for token in tokens {
                    match token {
                        ExpressionToken::Text(part) => text.push_str(part),
                        ExpressionToken::Reference(reference) => text.push_str(&spell(reference)?),
                    }
                }
                Ok(Text::Source(text))
            }
            Expression::Source { .. } => Err("it is source text of another dialect".into()),
        }
    }

    /// The text by which `parameter`'s record refers to `reference`: as a
    /// stored text of the same owner spells it, else by the quoted name with
    /// its owner's name.
    fn reference_text(
        &self,
        parameter: &DesignParameter,
        reference: &ParameterRef,
    ) -> Result<String, Unwritable> {
        let RefTarget::Parameter(target) = &reference.target else {
            return Err("it references a parameter of a document that was not read".into());
        };
        if reference.through.is_some() {
            return Err(format!("it references {target} through an occurrence").into());
        }
        let stored = &self.stored.design.parameters;
        let spelled = stored
            .iter()
            .filter(|candidate| candidate.owner == parameter.owner)
            .find_map(|candidate| {
                let text = self.stored_text(candidate)?;
                references(candidate)?
                    .spelled(text.trim())?
                    .into_iter()
                    .find_map(|(id, spelled)| (id == target).then(|| spelled.to_owned()))
            });
        if let Some(spelled) = spelled {
            return Ok(spelled);
        }
        let target = stored
            .iter()
            .find(|candidate| candidate.id == *target)
            .ok_or_else(|| format!("it references {target}, which the source does not hold"))?;
        let name = target
            .name
            .as_ref()
            .ok_or_else(|| format!("{} has no name", target.id))?;
        let name = match owner_name(&self.stored.design, target) {
            Some(owner) => format!("{name}@{owner}"),
            None => name.as_str().to_owned(),
        };
        Ok(format!("\"{}\"", name.replace('"', "\"\"")))
    }
}

/// Whether the source text `text` is one name.
fn is_one_name(text: &str) -> bool {
    expression_identifier_tokens(text).is_some_and(|tokens| {
        matches!(tokens.as_slice(), [name] if !name.is_syntax() && name.raw() == text.trim())
    })
}

/// The name of the feature that owns `parameter`.
fn owner_name<'a>(design: &'a Design, parameter: &DesignParameter) -> Option<&'a str> {
    let Some(ParameterOwner::Feature(owner)) = &parameter.owner else {
        return None;
    };
    design
        .features
        .iter()
        .find(|feature| feature.id == *owner)?
        .name
        .as_deref()
}

/// The parameters a definition refers to, in the order of its text.
pub(super) enum References<'a> {
    /// The text is one reference.
    One(&'a ParameterRef),
    /// The text holds references among other text.
    Tokens(&'a [ExpressionToken<ParameterRef>]),
}

/// The references of `parameter`'s definition.
pub(super) fn references(parameter: &DesignParameter) -> Option<References<'_>> {
    match &parameter.definition {
        ParameterDefinition::Expression(Expression::Neutral(Neutral(Node::Reference(
            reference,
        )))) => Some(References::One(reference)),
        ParameterDefinition::Expression(Expression::Source { tokens, .. }) => {
            Some(References::Tokens(tokens))
        }
        _ => None,
    }
}

impl<'a> References<'a> {
    /// Each parameter the definition refers to, with the part of `text`, the
    /// stored text of the definition, that names it.
    fn spelled<'t>(&self, text: &'t str) -> Option<Vec<(&'a ParameterId, &'t str)>> {
        let mut spelled = Vec::new();
        match self {
            Self::One(reference) => spelled.push((*reference, text)),
            Self::Tokens(tokens) => {
                let mut rest = text;
                let mut pending = None;
                for token in *tokens {
                    match token {
                        ExpressionToken::Text(part) => {
                            if let Some(reference) = pending.take() {
                                let at = rest.find(part.as_str()).filter(|at| *at > 0)?;
                                spelled.push((reference, &rest[..at]));
                                rest = &rest[at..];
                            }
                            rest = rest.strip_prefix(part.as_str())?;
                        }
                        ExpressionToken::Reference(reference) => {
                            if pending.replace(reference).is_some() {
                                return None;
                            }
                        }
                    }
                }
                match pending {
                    Some(reference) => spelled.push((reference, rest)),
                    None if rest.is_empty() => {}
                    None => return None,
                }
            }
        }
        Some(
            spelled
                .into_iter()
                .filter_map(|(reference, text)| match &reference.target {
                    RefTarget::Parameter(id) if !text.is_empty() => Some((id, text)),
                    _ => None,
                })
                .collect(),
        )
    }
}

/// The text of the literal `value` in `unit`, with the display sign of the
/// text `stored` it replaces.
fn literal_text(value: f64, unit: &Unit, stored: &str) -> Option<String> {
    let suffix = match unit.0.as_slice() {
        [] => "",
        [factor] if factor.power.get() == 1 => {
            LITERAL_UNITS
                .iter()
                .find(|(_, symbol)| *symbol == factor.symbol)?
                .0
        }
        _ => return None,
    };
    let literal = format!("{value}{suffix}");
    let stored = stored.trim();
    let display = dimension_display(stored);
    let prefixed = display.and_then(|_| {
        let at = stored.char_indices().map(|(at, _)| at).find(|at| {
            let rest = &stored[*at..];
            dimension_display(rest).is_none() && parse_parameter_literal(rest).is_some()
        })?;
        Some(format!("{}{literal}", &stored[..at]))
    });
    Some(
        prefixed
            .filter(|text| dimension_display(text) == display)
            .unwrap_or(literal),
    )
}

/// The relative difference up to which a stored dimension text states its
/// parameter's value.
const STORED_SCALE_TOLERANCE: f64 = 1.0e-9;

/// `value` in the scale of `stored`, where `stored` is a number with no unit
/// after an optional radius or diameter sign, and states `before`. A record
/// stores such a number in the part's display unit and the value in its
/// scalar. `None` where `stored` is no such text.
pub(super) fn stored_scale(
    stored: &str,
    before: Option<&ParameterValue>,
    value: Option<&ParameterValue>,
) -> Option<String> {
    let (Some(ParameterValue::Number(before)), Some(ParameterValue::Number(value))) =
        (before, value)
    else {
        return None;
    };
    let (before, value) = (before.get(), value.get());
    let text = stored.trim();
    let digits = text.find(|character: char| {
        character.is_ascii_digit() || character == '-' || character == '.'
    })?;
    let (sign, number) = text.split_at(digits);
    if !matches!(sign, "" | "R" | "r" | "\u{2300}" | "\u{00d8}") {
        return None;
    }
    let number = number
        .parse::<f64>()
        .ok()
        .filter(|number| number.is_finite())?;
    let same = (number - before).abs() <= STORED_SCALE_TOLERANCE * number.abs().max(before.abs());
    let scaled = if same {
        value
    } else if before == 0.0 {
        return None;
    } else {
        value * number / before
    };
    let scaled = cadmpeg_ir::scalar::FiniteReal::new(scaled)?;
    Some(format!(
        "{sign}{}",
        crate::history::literals::format_f64_literal(scaled)
    ))
}
