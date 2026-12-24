// SPDX-License-Identifier: Apache-2.0
//! Native Keywords parameter projection and equation evaluation.

use crate::classification::{classify, FeatureClass, NativeClassKind, TreeNodeRole};
use crate::design_read::parameters::{DimensionDisplay, Parameter, ParameterValue};
use crate::equation::{self, Name, Naming, ParameterNames};
use crate::records::{Feature, FeatureHistory};
use crate::resolved_features::sheet_classes::{BODY_CLASS, EDGE_FLANGE_CLASS, TEMPLATE_CLASS};
use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::design::ids::{FeatureId, ParameterId};
use cadmpeg_ir::scalar::{Angle, FiniteReal, Length};
use std::collections::{BTreeMap, HashMap, HashSet};

use crate::history::classify::{
    feature_family, feature_input_class, is_chamfer, is_extrude, is_fillet, is_offset_plane,
    HistoryMetadata, HistoryRoles,
};
use crate::history::literals::{
    dimension_display, format_angle_rad, format_f64_literal, format_length_mm,
    format_length_number, format_parameter_value, parse_angle_rad, parse_dimension_display_length,
    parse_parameter_literal, parse_positive_dimension_length_mm,
};
use crate::history::project::pattern::{pattern_form, NativePatternClass};
use crate::history::project::{
    neutral_feature_id, neutral_parameter_id, projected_parameter_names,
};

const EPS_PARAMETERS_EQUIVALENT_PARAMETER_VALUES_E9: f64 = 1.0e-9;

/// `expression` with each identifier that `aliases` names written as its
/// alias; `None` where it has no such identifier.
pub(crate) fn rewrite_parameter_expression(
    expression: &str,
    aliases: &HashMap<String, String>,
) -> Option<String> {
    let mut rewritten = String::new();
    let mut tail = 0;
    for name in equation::names(expression)? {
        let Some(replacement) = aliases.get(&*name.text) else {
            continue;
        };
        rewritten.push_str(&expression[tail..name.at.start]);
        if name.quoted || !unquoted_expression_identifier(replacement) {
            rewritten.push_str(&equation::quoted(replacement));
        } else {
            rewritten.push_str(replacement);
        }
        tail = name.at.end;
    }
    if tail == 0 {
        return None;
    }
    rewritten.push_str(&expression[tail..]);
    Some(rewritten)
}

fn unquoted_expression_identifier(value: &str) -> bool {
    let mut characters = value.chars();
    characters.next().is_some_and(|character| {
        !character.is_ascii_digit()
            && character != '.'
            && (character.is_ascii_alphanumeric() || matches!(character, '_' | '@' | '$'))
    }) && characters.all(|character| {
        character.is_ascii_alphanumeric() || matches!(character, '_' | '@' | '$' | '.')
    })
}

#[cfg(test)]
mod alias_tests;
pub(crate) mod eval;
#[cfg(test)]
mod literal_tests;

#[cfg(test)]
mod sheet_tests;

use self::eval::{exact_integer_f64, Equation};

/// The name of each feature of `histories` that has one, and the features
/// that own the global variables.
pub(crate) fn owners(
    histories: &[FeatureHistory],
) -> Result<(HashMap<FeatureId, String>, HashSet<FeatureId>), CodecError> {
    let mut names = HashMap::new();
    let mut globals = HashSet::new();
    for history in histories {
        let roles = HistoryRoles::new(&history.features);
        let metadata = HistoryMetadata::new(&history.features);
        for feature in &history.features {
            if metadata.contains(feature) {
                continue;
            }
            let id = neutral_feature_id(&feature.id)?;
            let role = roles.role(feature);
            if role == Some(TreeNodeRole::Equations) {
                globals.insert(id.clone());
            }
            if !feature.name.is_empty() {
                names.insert(id, feature.name.clone());
            }
        }
    }
    Ok((names, globals))
}

pub(crate) fn project_parameters(
    ctx: &DecodeContext<'_>,
    histories: &[FeatureHistory],
) -> Result<Vec<Parameter>, CodecError> {
    let (feature_names, global_owners) = owners(histories)?;
    let mut parameters = Vec::new();
    for history in histories {
        let metadata = HistoryMetadata::new(&history.features);
        for feature in &history.features {
            if metadata.contains(feature) {
                continue;
            }
            for (ordinal, name) in projected_parameter_names(feature).into_iter().enumerate() {
                let properties = feature
                    .dimension_properties
                    .get(&name)
                    .cloned()
                    .unwrap_or_default();
                let expression = &crate::design_v11::parameters::without_own_name(
                    &feature.parameters[name.as_str()],
                    &[
                        Some(name.as_str()),
                        properties.get("EquationId").map(String::as_str),
                    ],
                )
                .to_owned();
                let display = dimension_display(expression);
                let value = stated_parameter_value(feature, &name, expression, &properties);
                let ordinal_u32 = u32::try_from(ordinal).map_err(|_| {
                    CodecError::malformed("SLDPRT feature parameter ordinal exceeds u32")
                })?;
                let parameter = Parameter {
                    id: neutral_parameter_id(feature, ordinal)?,
                    owner: Some(neutral_feature_id(&feature.id)?),
                    ordinal: ordinal_u32,
                    properties,
                    name,
                    expression: expression.clone(),
                    display,
                    value,
                    dependencies: Vec::new(),
                    native_ref: None,
                    pmi: None,
                };
                parameters.push(parameter);
            }
        }
    }
    populate_parameter_dependencies(&mut parameters, &feature_names, &global_owners);
    order_parameters_by_dependencies(&mut parameters)?;
    evaluate_parameter_expressions(ctx, &mut parameters, &feature_names, &global_owners)?;
    for parameter in parameters
        .iter_mut()
        .filter(|parameter| parameter.value.is_none())
    {
        parameter.value = text_parameter_literal(&parameter.name, &parameter.expression);
    }
    Ok(parameters)
}

fn text_parameter_literal(name: &str, expression: &str) -> Option<ParameterValue> {
    bare_text_parameter_literal(expression)
        .or_else(|| formatted_text_dimension_literal(name, expression))
}

fn bare_text_parameter_literal(expression: &str) -> Option<ParameterValue> {
    let expression = expression.trim();
    if expression.is_empty()
        || expression.chars().any(|character| {
            matches!(
                character,
                '+' | '-' | '*' | '/' | '^' | '=' | '<' | '>' | '(' | ')' | ','
            )
        })
    {
        return None;
    }
    if equation::names(expression)?.iter().any(Name::is_definite) {
        return None;
    }
    Some(ParameterValue::String(expression.to_owned()))
}

fn formatted_text_dimension_literal(name: &str, expression: &str) -> Option<ParameterValue> {
    formatted_text_dimension_value(name, expression)
        .map(|value| ParameterValue::String(value.to_owned()))
}

fn formatted_text_dimension_value<'a>(name: &str, expression: &'a str) -> Option<&'a str> {
    let suffix = name.strip_prefix("TXD")?;
    if suffix.is_empty() || !suffix.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    let expression = expression.trim();
    let mut rest = expression;
    let mut tags = 0usize;
    while let Some(start) = rest.find('<') {
        if rest[..start].contains('>') {
            return None;
        }
        let after_start = &rest[start + 1..];
        let end = after_start.find('>')?;
        let tag = &after_start[..end];
        if tag.trim().is_empty() || tag.contains('<') {
            return None;
        }
        tags += 1;
        rest = &after_start[end + 1..];
    }
    (tags > 0 && !rest.contains('>')).then_some(expression)
}

/// Replace evaluable expressions with canonical literals in a temporary history projection.
///
/// Retained native histories keep their source expressions.
pub(super) fn apply_evaluated_parameters(
    ctx: &DecodeContext<'_>,
    histories: &mut [FeatureHistory],
) -> Result<(), CodecError> {
    let evaluated = project_parameters(ctx, histories)?;
    for feature in histories
        .iter_mut()
        .flat_map(|history| &mut history.features)
    {
        let owner = neutral_feature_id(&feature.id)?;
        let mut replacements = Vec::new();
        for (name, expression) in &feature.parameters {
            if parse_native_parameter_literal(feature, name.as_str(), expression).is_some() {
                continue;
            }
            let value = evaluated
                .iter()
                .rev()
                .find(|parameter| {
                    parameter.value.is_some()
                        && parameter.owner.as_ref() == Some(&owner)
                        && parameter.name == name.as_str()
                })
                .and_then(|parameter| parameter.value.as_ref());
            let Some(value) = value else {
                continue;
            };
            let value = match value {
                ParameterValue::String(value) => value.clone(),
                _ => format_parameter_value(value),
            };
            let name = cadmpeg_core::text::NonBlankString::new(name.as_str().to_owned())
                .ok_or_else(|| CodecError::malformed("blank SLDPRT evaluated parameter name"))?;
            replacements.push((name, value));
        }
        for (name, value) in replacements {
            feature.parameters.insert(name, value);
        }
    }
    Ok(())
}

/// The value a feature record states for its dimension `name`: the stored
/// `Value` property, else the expression literal.
pub(crate) fn stated_parameter_value(
    feature: &Feature,
    name: &str,
    expression: &str,
    properties: &std::collections::BTreeMap<cadmpeg_core::text::NonBlankString, String>,
) -> Option<ParameterValue> {
    let parse_value = |value: &str| match dimension_display(expression) {
        Some(DimensionDisplay::Diameter | DimensionDisplay::Radius) => {
            parse_dimension_display_length(value).map(ParameterValue::Length)
        }
        None => parse_native_parameter_literal(feature, name, value),
    };
    properties
        .get("Value")
        .and_then(|value| parse_value(value))
        .or_else(|| parse_value(expression))
}

pub(crate) fn parse_native_parameter_literal(
    feature: &Feature,
    name: &str,
    expression: &str,
) -> Option<ParameterValue> {
    if native_parameter_is_length(feature, name, Some(expression)) {
        return parse_positive_dimension_length_mm(expression)
            .map(Length::from)
            .map(ParameterValue::Length);
    }
    parse_parameter_literal(expression)
}

/// The name of the thickness dimension of the sheet-metal defaults that
/// `feature` holds: its one dimension whose name is not `D` and a number.
/// The application writes that name in its user-interface language.
pub(crate) fn sheet_thickness_name(feature: &Feature) -> Option<&str> {
    let holds_defaults = feature_family(feature, "SheetMetal")
        || matches!(
            feature.input_class.as_deref(),
            Some(TEMPLATE_CLASS | BODY_CLASS)
        );
    if !holds_defaults {
        return None;
    }
    let mut named = feature
        .parameters
        .keys()
        .filter(|name| !numbered_dimension(name.as_str()));
    let name = named.next()?;
    named.next().is_none().then_some(name.as_str())
}

/// Whether `name` is a numbered dimension name: `D`, digits, and an optional
/// `_` and digits.
pub(crate) fn numbered_dimension(name: &str) -> bool {
    let digits = |part: &str| !part.is_empty() && part.bytes().all(|byte| byte.is_ascii_digit());
    name.strip_prefix('D')
        .is_some_and(|rest| match rest.split_once('_') {
            Some((ordinal, copy)) => digits(ordinal) && digits(copy),
            None => digits(rest),
        })
}

pub(crate) fn native_parameter_is_length(
    feature: &Feature,
    name: &str,
    expression: Option<&str>,
) -> bool {
    if super::classify::is_thin_revolve(feature)
        && matches!(name, "D3" | "D4")
        && expression.is_none_or(|value| parse_angle_rad(value).is_none())
    {
        return true;
    }
    let cosmetic_thread = classify(feature) == Some(FeatureClass::CosmeticThread);
    if sheet_thickness_name(feature) == Some(name) {
        return true;
    }
    match name {
        "D7" if feature.input_class.as_deref() == Some(EDGE_FLANGE_CLASS) => true,
        "D1" => {
            is_extrude(feature)
                || is_fillet(feature)
                || is_chamfer(feature)
                || feature_family(feature, "Shell")
                || feature_family(feature, "Thicken")
                || feature_family(feature, "Thickness")
                || feature_input_class(feature, NativeClassKind::Thicken)
                || matches!(
                    classify(feature),
                    Some(
                        FeatureClass::Dome
                            | FeatureClass::Rib
                            | FeatureClass::OffsetSurface
                            | FeatureClass::ExtendSurface
                            | FeatureClass::RuledSurface
                    )
                )
                || (classify(feature) == Some(FeatureClass::MoveFace)
                    && feature.properties.get("Mode").is_some_and(|mode| {
                        mode.eq_ignore_ascii_case("Offset")
                            || mode.eq_ignore_ascii_case("Translate")
                    }))
                || is_offset_plane(feature)
                || cosmetic_thread
        }
        "D2" if cosmetic_thread => true,
        "D2" if is_extrude(feature) && extrude_second_side_blind(feature) => true,
        "D2" if is_chamfer(feature) => {
            expression.is_none_or(|value| parse_angle_rad(value).is_none())
        }
        "D3" if matches!(
            pattern_form(feature),
            Some(NativePatternClass::Linear | NativePatternClass::CurveDriven)
        ) =>
        {
            true
        }
        _ => {
            is_extrude(feature)
                && matches!(
                    feature.properties.get("EndCondition").map(String::as_str),
                    Some("Blind" | "Symmetric")
                )
                && feature.parameters.len() == 1
                && feature.parameters.contains_key(name)
        }
    }
}

/// Whether an extrude's second side is blind, its depth the `D2` dimension:
/// a second end condition `Blind`, or a `TwoSided` end condition.
fn extrude_second_side_blind(feature: &Feature) -> bool {
    feature.properties.get("EndCondition2").map(String::as_str) == Some("Blind")
        || feature.properties.get("EndCondition").map(String::as_str) == Some("TwoSided")
}

/// The expression of a native scalar `value` in metres or radians, in the
/// display form of `expression`, or `None` when the value in its unit is not
/// finite.
pub(crate) fn format_native_scalar(
    feature: &Feature,
    name: &str,
    value: f64,
    expression: Option<&str>,
) -> Option<String> {
    if let Some(display) = expression.and_then(dimension_display) {
        let prefix = match display {
            DimensionDisplay::Diameter => expression
                .filter(|value| value.trim().starts_with("&lt;MOD-DIAM&gt;"))
                .map_or("<MOD-DIAM>", |_| "&lt;MOD-DIAM&gt;"),
            DimensionDisplay::Radius => expression
                .filter(|value| value.trim().starts_with("&lt;MOD-RHO&gt;"))
                .map_or("<MOD-RHO>", |_| "&lt;MOD-RHO&gt;"),
        };
        Some(format!(
            "{prefix}{}",
            format_length_number(Length::new(value * 1000.0)?)
        ))
    } else if native_parameter_is_length(feature, name, expression) {
        Length::new(value * 1000.0).map(format_length_mm)
    } else if expression.and_then(parse_angle_rad).is_some() {
        Angle::new(value).map(format_angle_rad)
    } else {
        FiniteReal::new(value).map(format_f64_literal)
    }
}

fn project_parameter_dependencies(
    parameter: &Parameter,
    names: &ParameterNames,
) -> Vec<ParameterId> {
    let mut dependencies = Vec::new();
    for name in equation::names(&parameter.expression).into_iter().flatten() {
        let Some(dependency) = names.resolve(&name.text, parameter.owner.as_ref()) else {
            continue;
        };
        if dependency != &parameter.id && !dependencies.contains(dependency) {
            dependencies.push(dependency.clone());
        }
    }
    dependencies
}

fn populate_parameter_dependencies(
    parameters: &mut [Parameter],
    feature_names: &HashMap<FeatureId, String>,
    global_owners: &HashSet<FeatureId>,
) {
    let names = parameter_names(parameters, feature_names, global_owners);
    for parameter in parameters.iter_mut() {
        parameter.dependencies = project_parameter_dependencies(parameter, &names);
    }
}

fn order_parameters_by_dependencies(parameters: &mut [Parameter]) -> Result<(), CodecError> {
    let mut owner_order = Vec::new();
    let mut seen_owners = HashSet::new();
    let mut parameter_owners = HashMap::new();
    for parameter in parameters.iter() {
        let owner = parameter.owner.as_ref();
        if seen_owners.insert(owner) {
            owner_order.push(owner);
        }
        parameter_owners.insert(&parameter.id, owner);
    }
    let mut updates = Vec::new();
    for owner in owner_order {
        let mut remaining = Vec::new();
        for (index, parameter) in parameters.iter().enumerate() {
            if parameter.owner.as_ref() == owner {
                remaining.push(index);
            }
        }
        let mut ordered = Vec::new();
        let mut ordered_ids = HashSet::new();
        while !remaining.is_empty() {
            let mut next = None;
            for (position, index) in remaining.iter().enumerate() {
                if parameters[*index].dependencies.iter().all(|dependency| {
                    parameter_owners
                        .get(dependency)
                        .is_none_or(|dependency_owner| dependency_owner != &owner)
                        || ordered_ids.contains(dependency)
                }) {
                    next = Some(position);
                    break;
                }
            }
            let Some(position) = next else {
                ordered.clear();
                break;
            };
            let index = remaining.remove(position);
            let id = &parameters[index].id;
            ordered_ids.insert(id);
            ordered.push(index);
        }
        for (ordinal, index) in ordered.into_iter().enumerate() {
            let ordinal = u32::try_from(ordinal).map_err(|_| {
                CodecError::malformed("SLDPRT ordered parameter ordinal exceeds u32")
            })?;
            updates.push((index, ordinal));
        }
    }
    for (index, ordinal) in updates {
        parameters[index].ordinal = ordinal;
    }
    Ok(())
}

/// The names by which the texts of `parameters` reach them.
fn parameter_names(
    parameters: &[Parameter],
    feature_names: &HashMap<FeatureId, String>,
    global_owners: &HashSet<FeatureId>,
) -> ParameterNames {
    let mut names = ParameterNames::default();
    for parameter in parameters {
        let owner = parameter.owner.as_ref();
        names.insert(
            &parameter.id,
            &Naming {
                name: &parameter.name,
                equation_id: parameter.properties.get("EquationId").map(String::as_str),
                feature: owner,
                feature_name: owner
                    .and_then(|owner| feature_names.get(owner))
                    .map(String::as_str),
                global: owner.is_none_or(|owner| global_owners.contains(owner)),
            },
        );
    }
    names
}

/// Evaluates each parameter of `parameters`, which `histories` own, that
/// states no value.
pub(crate) fn evaluate_parameters(
    ctx: &DecodeContext<'_>,
    histories: &[FeatureHistory],
    parameters: &mut [Parameter],
) -> Result<(), CodecError> {
    let (names, globals) = owners(histories)?;
    evaluate_parameter_expressions(ctx, parameters, &names, &globals)
}

fn evaluate_parameter_expressions(
    ctx: &DecodeContext<'_>,
    parameters: &mut [Parameter],
    feature_names: &HashMap<FeatureId, String>,
    global_owners: &HashSet<FeatureId>,
) -> Result<(), CodecError> {
    let names = parameter_names(parameters, feature_names, global_owners);
    let mut values = HashMap::new();
    let mut waiting = Vec::new();
    for (index, parameter) in parameters.iter().enumerate() {
        match &parameter.value {
            Some(value) => insert_parameter_value(&mut values, &parameter.id, value),
            None => waiting.push((index, Equation::read(&parameter.expression))),
        }
    }
    let mut evaluated = Vec::new();
    loop {
        let before = evaluated.len();
        let mut unvalued = Vec::new();
        for (index, equation) in waiting {
            let parameter = &parameters[index];
            let read = |name: &str| values.get(names.resolve(name, parameter.owner.as_ref())?);
            match equation.value(ctx, read)? {
                Some(value) => {
                    insert_parameter_value(&mut values, &parameter.id, &value);
                    evaluated.push((index, value));
                }
                None => unvalued.push((index, equation)),
            }
        }
        if evaluated.len() == before {
            break;
        }
        waiting = unvalued;
    }
    for (index, value) in evaluated {
        parameters[index].value = Some(value);
    }
    Ok(())
}

fn insert_parameter_value(
    values: &mut HashMap<ParameterId, ParameterValue>,
    id: &ParameterId,
    value: &ParameterValue,
) {
    let value = value.clone();
    values.insert(id.clone(), value);
}

pub(crate) fn parameters_with_unresolved_references(
    parameters: &[Parameter],
    feature_names: &HashMap<FeatureId, String>,
    global_owners: &HashSet<FeatureId>,
) -> usize {
    let names = parameter_names(parameters, feature_names, global_owners);
    parameters
        .iter()
        .filter(|parameter| {
            let owner = parameter.owner.as_ref();
            equation::names(&parameter.expression).is_none_or(|stated| {
                stated.iter().any(|name| {
                    name.is_definite()
                        && names
                            .resolve(&name.text, owner)
                            .is_none_or(|dependency| dependency == &parameter.id)
                })
            })
        })
        .count()
}

pub(crate) fn parameters_with_unevaluable_expressions(
    ctx: &DecodeContext<'_>,
    parameters: &[Parameter],
    feature_names: &HashMap<FeatureId, String>,
    global_owners: &HashSet<FeatureId>,
    configurations: &[&BTreeMap<ParameterId, ParameterValue>],
) -> Result<usize, CodecError> {
    if parameters.is_empty() {
        return Ok(0);
    }
    let names = parameter_names(parameters, feature_names, global_owners);
    let mut states = parameter_value_states(parameters, configurations, false);
    let mut count = 0;
    for parameter in parameters {
        let equation = Equation::read(&parameter.expression);
        for values in &mut states {
            let own = values.remove_entry(&parameter.id);
            let read = |name: &str| values.get(names.resolve(name, parameter.owner.as_ref())?);
            let evaluated = equation.value(ctx, read)?;
            if let Some((id, value)) = own {
                values.insert(id, value);
            }
            if evaluated.is_none()
                && text_parameter_literal(&parameter.name, &parameter.expression).is_none()
            {
                count += 1;
                break;
            }
        }
    }
    Ok(count)
}

pub(crate) fn parameters_with_incoherent_dependencies(
    parameters: &[Parameter],
    feature_names: &HashMap<FeatureId, String>,
    global_owners: &HashSet<FeatureId>,
) -> usize {
    let names = parameter_names(parameters, feature_names, global_owners);
    parameters
        .iter()
        .filter(|parameter| {
            parameter.dependencies != project_parameter_dependencies(parameter, &names)
        })
        .count()
}

pub(crate) fn parameters_with_incoherent_evaluated_values(
    ctx: &DecodeContext<'_>,
    parameters: &[Parameter],
    feature_names: &HashMap<FeatureId, String>,
    global_owners: &HashSet<FeatureId>,
    configurations: &[&BTreeMap<ParameterId, ParameterValue>],
) -> Result<usize, CodecError> {
    if parameters.is_empty() {
        return Ok(0);
    }
    let names = parameter_names(parameters, feature_names, global_owners);
    let mut states = parameter_value_states(parameters, configurations, true);
    let mut count = 0;
    for parameter in parameters
        .iter()
        .filter(|parameter| !parameter.dependencies.is_empty())
    {
        let equation = Equation::read(&parameter.expression);
        for values in &mut states {
            let own = values.remove_entry(&parameter.id);
            let read = |name: &str| values.get(names.resolve(name, parameter.owner.as_ref())?);
            let evaluated = equation.value(ctx, read)?;
            let incoherent =
                own.as_ref()
                    .zip(evaluated.as_ref())
                    .is_some_and(|((_, actual), evaluated)| {
                        !equivalent_parameter_values(actual, evaluated)
                    });
            if let Some((id, value)) = own {
                values.insert(id, value);
            }
            if incoherent {
                count += 1;
                break;
            }
        }
    }
    Ok(count)
}

fn parameter_value_states(
    parameters: &[Parameter],
    configurations: &[&BTreeMap<ParameterId, ParameterValue>],
    include_global: bool,
) -> Vec<HashMap<ParameterId, ParameterValue>> {
    let make_state = |configuration: Option<&BTreeMap<ParameterId, ParameterValue>>| {
        let mut values = HashMap::new();
        for parameter in parameters {
            if let Some(value) = &parameter.value {
                insert_parameter_value(&mut values, &parameter.id, value);
            }
        }
        if let Some(configuration) = configuration {
            for (id, value) in configuration {
                insert_parameter_value(&mut values, id, value);
            }
        }
        values
    };
    let mut states = Vec::new();
    if include_global || configurations.is_empty() {
        states.push(make_state(None));
    }
    for configuration in configurations {
        states.push(make_state(Some(configuration)));
    }
    states
}

pub(crate) fn equivalent_parameter_values(left: &ParameterValue, right: &ParameterValue) -> bool {
    let close = |left: f64, right: f64| {
        (left - right).abs()
            <= EPS_PARAMETERS_EQUIVALENT_PARAMETER_VALUES_E9 * (1.0 + left.abs().max(right.abs()))
    };
    match (left, right) {
        (ParameterValue::Length(left), ParameterValue::Length(right)) => {
            close(left.get(), right.get())
        }
        (ParameterValue::Angle(left), ParameterValue::Angle(right)) => {
            close(left.get(), right.get())
        }
        (ParameterValue::Real(left), ParameterValue::Real(right)) => close(left.get(), right.get()),
        (ParameterValue::Integer(left), ParameterValue::Integer(right)) => left == right,
        (ParameterValue::Boolean(left), ParameterValue::Boolean(right)) => left == right,
        (ParameterValue::Integer(integer), ParameterValue::Real(real))
        | (ParameterValue::Real(real), ParameterValue::Integer(integer)) => {
            exact_integer_f64(*integer) == Some(real.get())
        }
        _ => false,
    }
}
