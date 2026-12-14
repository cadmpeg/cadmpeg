// SPDX-License-Identifier: Apache-2.0
//! `cadmpeg query params`: one row per design parameter.

use std::path::PathBuf;

use anyhow::{bail, Result};
use cadmpeg_ir::design::configuration::{DesignConfiguration, ParameterOverride};
use cadmpeg_ir::design::dimension::{ParameterRef, RefTarget};
use cadmpeg_ir::design::expr::{print, Expression, ExpressionToken};
use cadmpeg_ir::design::ids::{ConfigurationId, ParameterId};
use cadmpeg_ir::design::parameter::{ParameterDefinition, ParameterValue};
use cadmpeg_ir::design::units::{Quantity, Unit, ValueKind};
use cadmpeg_ir::ids::ProductDefinitionId;
use cadmpeg_ir::CadIr;
use cadmpeg_registry::InputCatalog;
use clap::Args;
use serde::Serialize;

use super::semantic::{
    self, cells, edit, json_text, object, scope_choices, yes_no, ScopeChoice, Table,
};
use crate::application::refusal::ApplicationError;

const HEADER: &[&str] = &[
    "scope",
    "id",
    "name",
    "kind",
    "unit",
    "driver",
    "expression",
    "value",
    "overridden",
];

/// Arguments for `query params`.
#[derive(Debug, Args)]
pub(crate) struct ParamsArgs {
    /// CADIR document, native CAD file, or `-` for CADIR JSON on standard input.
    #[arg(value_name = "FILE")]
    file: PathBuf,
    /// Print the query envelope instead of the table.
    #[arg(long)]
    json: bool,
    /// Product definition: exact id, unique definition name, or unique id suffix.
    #[arg(long, value_name = "ID")]
    scope: Option<String>,
    /// Configuration of the scope: exact id, unique name, or unique id suffix.
    #[arg(long, value_name = "ID")]
    config: Option<String>,
    /// Native decode selection.
    #[command(flatten)]
    decode: super::load::QueryDecodeArgs,
}

/// Runs `query params`.
pub(super) fn run(inputs: &InputCatalog, args: &ParamsArgs) -> Result<(), ApplicationError> {
    let ir = semantic::load_design(inputs, &args.file, &args.decode, "params")?;
    render(&ir, args).map_err(ApplicationError::from)
}

fn render(ir: &CadIr, args: &ParamsArgs) -> Result<()> {
    let choices = scope_choices(ir, args.scope.as_deref(), args.config.as_deref())?;
    semantic::emit(args.json, &table(ir, &choices)?)
}

fn table(ir: &CadIr, choices: &[ScopeChoice]) -> Result<Table> {
    let mut rows = Vec::new();
    let mut json_rows = Vec::new();
    for choice in choices {
        match &choice.configuration {
            Some(configuration) => {
                let configured = ir
                    .configured_parameters(&choice.definition, configuration)
                    .map_err(edit)?;
                for (id, state) in &configured {
                    let record = parameter(ir, id)?;
                    let shown = shown(
                        ir,
                        choice,
                        &Source::of(record, state.expression.as_ref(), state.value.as_ref()),
                    )?;
                    push(&shown, &mut rows, &mut json_rows);
                }
            }
            None => {
                let mut records: Vec<_> = ir
                    .design
                    .parameters
                    .iter()
                    .filter(|record| record.scope == choice.definition)
                    .collect();
                records.sort_by(|left, right| left.id.cmp(&right.id));
                for record in records {
                    let entry = arranged_parameter(ir, &choice.definition, &record.id);
                    let value = match entry {
                        Some(entry) => entry.value.as_ref(),
                        None => ir.parameter_cache(&record.id, None).map_err(edit)?,
                    };
                    let expression = entry
                        .and_then(|entry| entry.expression.as_ref())
                        .or_else(|| base_expression(&record.definition));
                    let shown = shown(ir, choice, &Source::of(record, expression, value))?;
                    push(&shown, &mut rows, &mut json_rows);
                }
            }
        }
    }
    Ok(Table {
        view: "params",
        header: HEADER,
        rows,
        json_rows,
        empty_note: "(no parameters)",
    })
}

struct Shown {
    scope: String,
    id: String,
    name: String,
    kind: String,
    unit: String,
    driver: &'static str,
    expression: String,
    value: String,
    overridden: &'static str,
    expression_form: serde_json::Value,
    value_form: serde_json::Value,
}

struct Source<'a> {
    id: &'a ParameterId,
    name: Option<&'a str>,
    kind: Option<&'a ValueKind>,
    unit: Option<&'a Unit>,
    definition: &'a ParameterDefinition,
    expression: Option<&'a Expression>,
    value: Option<&'a ParameterValue>,
}

impl<'a> Source<'a> {
    fn of(
        record: &'a cadmpeg_ir::design::parameter::DesignParameter,
        expression: Option<&'a Expression>,
        value: Option<&'a ParameterValue>,
    ) -> Self {
        Self {
            id: &record.id,
            name: record
                .name
                .as_ref()
                .map(cadmpeg_core::text::NonBlankString::as_str),
            kind: record.kind.as_ref(),
            unit: record.unit.as_ref(),
            definition: &record.definition,
            expression,
            value,
        }
    }
}

fn shown(ir: &CadIr, choice: &ScopeChoice, source: &Source<'_>) -> Result<Shown> {
    Ok(Shown {
        scope: choice.definition.as_str().to_owned(),
        id: source.id.as_str().to_owned(),
        name: source.name.unwrap_or("").to_owned(),
        kind: source.kind.map(kind_text).unwrap_or_default(),
        unit: source.unit.map(unit_text).unwrap_or_default(),
        driver: driver_text(source.definition, source.expression),
        expression: source
            .expression
            .map(|expression| expression_text(ir, expression))
            .unwrap_or_default(),
        value: source.value.map(value_text).unwrap_or_default(),
        overridden: yes_no(parameter_overridden(
            ir,
            &choice.definition,
            choice.configuration.as_ref(),
            source.id,
        )?),
        expression_form: source.expression.map_or(serde_json::Value::Null, json_form),
        value_form: source.value.map_or(serde_json::Value::Null, json_form),
    })
}

fn push(shown: &Shown, rows: &mut Vec<Vec<String>>, json_rows: &mut Vec<serde_json::Value>) {
    rows.push(cells(&[
        &shown.scope,
        &shown.id,
        &shown.name,
        &shown.kind,
        &shown.unit,
        shown.driver,
        &shown.expression,
        &shown.value,
        shown.overridden,
    ]));
    json_rows.push(object(vec![
        ("scope", json_text(&shown.scope)),
        ("id", json_text(&shown.id)),
        ("name", json_text(&shown.name)),
        ("kind", json_text(&shown.kind)),
        ("unit", json_text(&shown.unit)),
        ("driver", json_text(shown.driver)),
        ("expression", json_text(&shown.expression)),
        ("value", json_text(&shown.value)),
        ("overridden", json_text(shown.overridden)),
        ("expression_form", shown.expression_form.clone()),
        ("value_form", shown.value_form.clone()),
    ]));
}

fn parameter<'a>(
    ir: &'a CadIr,
    id: &ParameterId,
) -> Result<&'a cadmpeg_ir::design::parameter::DesignParameter> {
    ir.design
        .parameters
        .iter()
        .find(|record| &record.id == id)
        .ok_or_else(|| anyhow::anyhow!("parameter {} is not in the document", id.as_str()))
}

fn base_expression(definition: &ParameterDefinition) -> Option<&Expression> {
    match definition {
        ParameterDefinition::Expression(expression) => Some(expression),
        ParameterDefinition::Driven
        | ParameterDefinition::Assigned(_)
        | ParameterDefinition::Unset => None,
    }
}

fn driver_text(definition: &ParameterDefinition, expression: Option<&Expression>) -> &'static str {
    if expression.is_some() {
        return "expression";
    }
    match definition {
        ParameterDefinition::Expression(_) => "expression",
        ParameterDefinition::Driven => "driven",
        ParameterDefinition::Assigned(_) => "assigned",
        ParameterDefinition::Unset => "unset",
    }
}

fn parameter_overridden(
    ir: &CadIr,
    scope: &ProductDefinitionId,
    configuration: Option<&ConfigurationId>,
    parameter: &ParameterId,
) -> Result<bool> {
    let chain = match configuration {
        Some(configuration) => configuration_chain(ir, configuration)?,
        None => Vec::new(),
    };
    if chain
        .iter()
        .any(|level| level.overrides.parameters.contains_key(parameter))
    {
        return Ok(true);
    }
    Ok(semantic::arrangements_in_force(ir, scope, &chain)
        .iter()
        .any(|arrangement| arrangement.overrides.parameters.contains_key(parameter)))
}

fn arranged_parameter<'a>(
    ir: &'a CadIr,
    scope: &ProductDefinitionId,
    parameter: &ParameterId,
) -> Option<&'a ParameterOverride> {
    semantic::arrangements_in_force(ir, scope, &[])
        .into_iter()
        .find_map(|arrangement| arrangement.overrides.parameters.get(parameter))
}

fn configuration_chain<'a>(
    ir: &'a CadIr,
    configuration: &ConfigurationId,
) -> Result<Vec<&'a cadmpeg_ir::design::configuration::DesignConfiguration>> {
    let mut chain: Vec<&DesignConfiguration> = Vec::new();
    let mut next = Some(configuration);
    while let Some(id) = next {
        if chain.iter().any(|seen| &seen.id == id) {
            bail!("configuration {} is part of a parent cycle", id.as_str());
        }
        let Some(found) = ir
            .design
            .configurations
            .iter()
            .find(|candidate| &candidate.id == id)
        else {
            bail!("configuration {} is not in the document", id.as_str());
        };
        chain.push(found);
        next = found.parent.as_ref();
    }
    Ok(chain)
}

fn expression_text(ir: &CadIr, expression: &Expression) -> String {
    match expression {
        Expression::Neutral(neutral) => match print(&neutral.0) {
            Ok(wire) => substitute(&wire.text, &wire.refs, ir),
            Err(_) => String::new(),
        },
        Expression::Source { tokens, .. } => {
            tokens.iter().map(|token| token_text(ir, token)).collect()
        }
    }
}

fn token_text(ir: &CadIr, token: &ExpressionToken<ParameterRef>) -> String {
    match token {
        ExpressionToken::Text(text) => text.clone(),
        ExpressionToken::Reference(reference) => reference_label(ir, reference),
    }
}

fn substitute(text: &str, refs: &[ParameterRef], ir: &CadIr) -> String {
    let mut out = String::new();
    let mut index = 0;
    while index < text.len() {
        if text.as_bytes()[index] == b'"' {
            let end = quoted_end(text, index);
            out.push_str(&text[index..end]);
            index = end;
            continue;
        }
        let rest = &text[index..];
        let special = rest.find(['$', '"']).unwrap_or(rest.len());
        if special > 0 {
            let end = index.checked_add(special).unwrap_or(text.len());
            out.push_str(&text[index..end]);
            index = end;
            continue;
        }
        let tail = &text[index + 1..];
        let digits = tail.bytes().take_while(u8::is_ascii_digit).count();
        if digits == 0 {
            out.push('$');
            index = index.checked_add(1).unwrap_or(text.len());
            continue;
        }
        let number = &tail[..digits];
        match reference_at(number, refs, ir) {
            Some(name) => out.push_str(&name),
            None => {
                out.push('$');
                out.push_str(number);
            }
        }
        index = index
            .checked_add(1)
            .and_then(|next| next.checked_add(digits))
            .unwrap_or(text.len());
    }
    out
}

fn quoted_end(text: &str, open: usize) -> usize {
    let Some(body) = open.checked_add(1).and_then(|start| text.get(start..)) else {
        return text.len();
    };
    let mut chars = body.char_indices();
    while let Some((offset, character)) = chars.next() {
        let Some(at) = open
            .checked_add(1)
            .and_then(|start| start.checked_add(offset))
        else {
            return text.len();
        };
        if character == '\\' {
            if chars.next().is_none() {
                return text.len();
            }
            continue;
        }
        if character == '"' {
            return at.checked_add(character.len_utf8()).unwrap_or(text.len());
        }
    }
    text.len()
}

fn reference_at(number: &str, refs: &[ParameterRef], ir: &CadIr) -> Option<String> {
    let index = parse_index(number)?;
    refs.get(index)
        .map(|reference| reference_label(ir, reference))
}

fn parse_index(number: &str) -> Option<usize> {
    let mut value = 0_usize;
    for byte in number.bytes() {
        let digit = usize::from(byte.checked_sub(b'0')?);
        value = value.checked_mul(10)?.checked_add(digit)?;
    }
    Some(value)
}

fn reference_label(ir: &CadIr, reference: &ParameterRef) -> String {
    match &reference.target {
        RefTarget::Parameter(id) => ir
            .design
            .parameters
            .iter()
            .find(|record| &record.id == id)
            .and_then(|record| record.name.as_ref())
            .map_or_else(|| id.as_str().to_owned(), |name| spell_name(name.as_str())),
        RefTarget::External { name, .. } => spell_name(name.as_str()),
    }
}

fn spell_name(name: &str) -> String {
    if is_identifier(name) {
        name.to_owned()
    } else {
        format!("\"{}\"", name.replace('\\', "\\\\").replace('"', "\\\""))
    }
}

fn is_identifier(name: &str) -> bool {
    let mut chars = name.chars();
    match chars.next() {
        Some(first) if first.is_ascii_alphabetic() || first == '_' => {
            chars.all(|character| character.is_ascii_alphanumeric() || character == '_')
        }
        _ => false,
    }
}

fn kind_text(kind: &ValueKind) -> String {
    match kind {
        ValueKind::Quantity(quantity) => quantity_text(*quantity),
        ValueKind::Integer => "integer".to_owned(),
        ValueKind::Boolean => "boolean".to_owned(),
        ValueKind::Text => "text".to_owned(),
        ValueKind::Native(name) => name.as_str().to_owned(),
    }
}

fn quantity_text(quantity: Quantity) -> String {
    match (
        quantity.length,
        quantity.mass,
        quantity.angle,
        quantity.time,
    ) {
        (1, 0, 0, 0) => "length".to_owned(),
        (0, 0, 1, 0) => "angle".to_owned(),
        (2, 0, 0, 0) => "area".to_owned(),
        (3, 0, 0, 0) => "volume".to_owned(),
        (0, 1, 0, 0) => "mass".to_owned(),
        (0, 0, 0, 1) => "time".to_owned(),
        (0, 0, 0, 0) => "real".to_owned(),
        (length, mass, angle, time) => format!("quantity:{length},{mass},{angle},{time}"),
    }
}

fn unit_text(unit: &Unit) -> String {
    let mut out = String::new();
    for (index, factor) in unit.0.iter().enumerate() {
        let power = i32::from(factor.power.get());
        let magnitude = if index == 0 {
            power
        } else {
            out.push(if power > 0 { '*' } else { '/' });
            power.abs()
        };
        out.push_str(factor.symbol.name());
        if magnitude != 1 {
            out.push('^');
            out.push_str(&magnitude.to_string());
        }
    }
    out
}

fn value_text(value: &ParameterValue) -> String {
    match value {
        ParameterValue::Number(number) => number.get().to_string(),
        ParameterValue::Integer(value) => value.to_string(),
        ParameterValue::Boolean(value) => value.to_string(),
        ParameterValue::Text(value) => value.clone(),
    }
}

fn json_form<T: Serialize>(value: &T) -> serde_json::Value {
    cadmpeg_core::serde_erase::json::to_value(value).unwrap_or(serde_json::Value::Null)
}

#[cfg(test)]
mod tests {
    use cadmpeg_ir::design::dimension::RefTarget;

    use super::{substitute, CadIr, ParameterId, ParameterRef};

    #[test]
    fn substitute_keeps_a_quoted_reference() {
        let parameter = ParameterId::try_from("test:query:parameter#w".to_owned()).unwrap();
        let reference = ParameterRef {
            target: RefTarget::Parameter(parameter),
            through: None,
        };
        let text = r#"if($0 > 0[mm], "$0", "ok")"#;
        assert_eq!(
            substitute(text, &[reference], &CadIr::empty()),
            r#"if(test:query:parameter#w > 0[mm], "$0", "ok")"#
        );
    }
}
