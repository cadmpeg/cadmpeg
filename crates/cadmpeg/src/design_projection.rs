// SPDX-License-Identifier: Apache-2.0
//! The resolved design of one scope as every command reads it.
//!
//! `query params`, `query features`, and `diff --design` read parameters and
//! timeline features through [`project`]. A scope resolves in one
//! configuration, or in its base with the active arrangements where it has
//! none. A suppression that no level, feature, or Boolean cache states is
//! unknown.
//!
//! Numbers print in the parameter's stated unit, rounded to
//! twelve significant digits.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::cell::OnceCell;
use std::collections::HashMap;

use cadmpeg_ir::attributes::SourceAttribute;
use cadmpeg_ir::design::configuration::DesignConfiguration;
use cadmpeg_ir::design::container::Container;
use cadmpeg_ir::design::dimension::{ParameterRef, RefTarget};
use cadmpeg_ir::design::evaluation::Evaluation;
use cadmpeg_ir::design::expr::{print, ExprError, Expression, ExpressionToken};
use cadmpeg_ir::design::feature::{
    Feature, FeatureDefinition, FeatureOperation, OperationFamily, StoredOrigin,
};
use cadmpeg_ir::design::ids::{ConfigurationId, ContainerId, FeatureId, ParameterId};
use cadmpeg_ir::design::parameter::{
    DesignParameter, ParameterDefinition, ParameterOwner, ParameterValue,
};
use cadmpeg_ir::design::refs::{Member, Position};
use cadmpeg_ir::design::units::{Quantity, Unit, ValueKind};
use cadmpeg_ir::ids::{AttributeId, ProductDefinitionId};
use cadmpeg_ir::queries::configured::ConfiguredFeature;
use cadmpeg_ir::queries::history::query::{DesignDependencies, HistoryEntry};
use cadmpeg_ir::queries::EditError;
use cadmpeg_ir::CadIr;

use crate::digits::number;
use crate::selection::{select, Candidate, Selector};

pub(crate) struct ScopeProjection<'a> {
    pub(crate) label: Option<String>,
    pub(crate) parameters: Vec<ProjectedParameter<'a>>,
    pub(crate) features: Vec<ProjectedFeature<'a>>,
}

pub(crate) struct ProjectedParameter<'a> {
    pub(crate) record: &'a DesignParameter,
    pub(crate) owner: Option<String>,
    pub(crate) key: Option<String>,
    pub(crate) expression: Option<Expression>,
    pub(crate) value: Option<ParameterValue>,
    pub(crate) overridden: bool,
}

pub(crate) struct ProjectedFeature<'a> {
    pub(crate) entry: HistoryEntry,
    pub(crate) feature: &'a Feature,
    pub(crate) key: Option<String>,
    configured: Option<ConfiguredFeature>,
    pub(crate) suppressed: Option<bool>,
}

impl ProjectedFeature<'_> {
    pub(crate) fn definition(&self) -> &FeatureDefinition {
        self.configured
            .as_ref()
            .and_then(|state| state.definition.as_ref())
            .unwrap_or(&self.feature.definition)
    }

    pub(crate) fn operation(&self) -> &FeatureOperation {
        &self.definition().operation
    }

    pub(crate) fn name(&self) -> Option<&str> {
        self.feature
            .name
            .as_deref()
            .map(str::trim)
            .filter(|name| !name.is_empty())
    }
}

pub(crate) fn project<'a>(
    index: &DesignIndex<'a>,
    dependencies: &DesignDependencies,
    scope: &ProductDefinitionId,
    configuration: Option<&ConfigurationId>,
) -> Result<ScopeProjection<'a>, EditError> {
    let ir = index.ir;
    let mut configured = ir.configured_parameters(scope, configuration)?;
    let mut states = ir.configured_feature_states(scope, configuration)?;
    let records = parameter_order(ir, scope);
    let owners: Vec<Option<String>> = records
        .iter()
        .map(|record| record.owner.as_ref().and_then(|owner| index.label(owner)))
        .collect();
    let keys = parameter_keys(&records, &owners);
    let mut parameters = Vec::with_capacity(records.len());
    for ((record, owner), key) in records.into_iter().zip(owners).zip(keys) {
        let state = configured.remove(&record.id);
        let (expression, value, overridden) = match state {
            Some(state) => (state.expression, state.value, state.overridden),
            None => (
                base_expression(&record.definition),
                record.value.clone(),
                false,
            ),
        };
        parameters.push(ProjectedParameter {
            record,
            owner,
            key,
            expression,
            value,
            overridden,
        });
    }
    let mut features = Vec::new();
    for entry in dependencies.scope_timeline(scope) {
        let feature = index
            .feature(&entry.feature)
            .ok_or_else(|| EditError::UnknownFeature(entry.feature.clone()))?;
        let configured = states.remove(&entry.feature);
        features.push(ProjectedFeature {
            suppressed: configured.as_ref().and_then(|state| state.suppressed),
            entry,
            feature,
            key: None,
            configured,
        });
    }
    let unique_features: Vec<Option<String>> = {
        let unique =
            cadmpeg_core::decode::unique_keys(features.iter().filter_map(ProjectedFeature::name));
        features
            .iter()
            .map(|feature| {
                feature
                    .name()
                    .filter(|name| unique.contains(name))
                    .map(str::to_owned)
            })
            .collect()
    };
    for (feature, key) in features.iter_mut().zip(unique_features) {
        feature.key = key;
    }
    Ok(ScopeProjection {
        label: definition_name(ir, scope),
        parameters,
        features,
    })
}

fn parameter_order<'a>(ir: &'a CadIr, scope: &ProductDefinitionId) -> Vec<&'a DesignParameter> {
    let mut groups: HashMap<Option<&ParameterOwner>, usize> = HashMap::new();
    let mut records: Vec<(usize, usize, &DesignParameter)> = Vec::new();
    for (index, record) in ir
        .design
        .parameters
        .iter()
        .filter(|record| &record.scope == scope)
        .enumerate()
    {
        let next = groups.len();
        let group = *groups.entry(record.owner.as_ref()).or_insert(next);
        records.push((group, index, record));
    }
    records.sort_by_key(|(group, index, record)| {
        (*group, record.position.is_none(), record.position, *index)
    });
    records.into_iter().map(|(_, _, record)| record).collect()
}

fn parameter_keys(records: &[&DesignParameter], owners: &[Option<String>]) -> Vec<Option<String>> {
    let bare: Vec<Option<&str>> = records
        .iter()
        .map(|record| {
            record
                .name
                .as_ref()
                .map(|name| name.as_str().trim())
                .filter(|name| !name.is_empty())
        })
        .collect();
    let qualified: Vec<Option<String>> = bare
        .iter()
        .zip(owners)
        .map(|(name, owner)| Some(format!("{}.{}", owner.as_ref()?, (*name)?)))
        .collect();
    let bare_names =
        cadmpeg_core::decode::unique_index(bare.iter().flatten().map(|name| (*name, ())));
    let unique_qualified =
        cadmpeg_core::decode::unique_keys(qualified.iter().flatten().map(String::as_str));
    bare.iter()
        .zip(&qualified)
        .map(|(name, qualified)| {
            if let Some(name) = name.filter(|name| bare_names.get(name) == Some(&Some(()))) {
                return Some(name.to_owned());
            }
            qualified
                .as_ref()
                .filter(|qualified| unique_qualified.contains(qualified.as_str()))
                .filter(|qualified| !bare_names.contains_key(qualified.as_str()))
                .cloned()
        })
        .collect()
}

fn base_expression(definition: &ParameterDefinition) -> Option<Expression> {
    match definition {
        ParameterDefinition::Expression(expression) => Some(expression.clone()),
        ParameterDefinition::Driven
        | ParameterDefinition::Assigned(_)
        | ParameterDefinition::Unset => None,
    }
}

pub(crate) struct DesignIndex<'a> {
    pub(crate) ir: &'a CadIr,
    parameters: OnceCell<HashMap<&'a ParameterId, &'a DesignParameter>>,
    features: OnceCell<HashMap<&'a FeatureId, &'a Feature>>,
    containers: OnceCell<HashMap<&'a ContainerId, &'a Container>>,
    attributes: OnceCell<HashMap<&'a AttributeId, &'a SourceAttribute>>,
}

impl<'a> DesignIndex<'a> {
    pub(crate) fn new(ir: &'a CadIr) -> Self {
        Self {
            ir,
            parameters: OnceCell::new(),
            features: OnceCell::new(),
            containers: OnceCell::new(),
            attributes: OnceCell::new(),
        }
    }

    pub(crate) fn parameter(&self, id: &ParameterId) -> Option<&'a DesignParameter> {
        lookup(
            &self.parameters,
            &self.ir.design.parameters,
            |parameter| &parameter.id,
            id,
        )
    }

    fn feature(&self, id: &FeatureId) -> Option<&'a Feature> {
        lookup(
            &self.features,
            &self.ir.design.features,
            |feature| &feature.id,
            id,
        )
    }

    pub(crate) fn feature_name(&self, id: &FeatureId) -> Option<&'a str> {
        self.feature(id)?.name.as_deref()
    }

    fn label(&self, owner: &ParameterOwner) -> Option<String> {
        let raw = match owner {
            ParameterOwner::Feature(id) => self.feature_name(id),
            ParameterOwner::Container(id) => match lookup(
                &self.containers,
                &self.ir.design.containers,
                Container::id,
                id,
            )? {
                Container::Ordered { name, .. } | Container::Unordered { name, .. } => {
                    name.as_deref()
                }
                Container::Unstated { .. } => None,
            },
            ParameterOwner::Attribute(id) => lookup(
                &self.attributes,
                &self.ir.model.attributes,
                |attribute| &attribute.id,
                id,
            )
            .map(|attribute| attribute.name.as_str()),
        };
        raw.map(str::trim)
            .filter(|name| !name.is_empty())
            .map(str::to_owned)
    }
}

fn lookup<'a, K: Eq + std::hash::Hash, V>(
    cell: &OnceCell<HashMap<&'a K, &'a V>>,
    items: &'a [V],
    key: impl Fn(&'a V) -> &'a K,
    id: &K,
) -> Option<&'a V> {
    cell.get_or_init(|| first_by_id(items, key))
        .get(id)
        .copied()
}

fn first_by_id<'a, I: Eq + std::hash::Hash, T>(
    records: &'a [T],
    id: impl Fn(&'a T) -> &'a I,
) -> HashMap<&'a I, &'a T> {
    let mut index = HashMap::with_capacity(records.len());
    for record in records {
        index.entry(id(record)).or_insert(record);
    }
    index
}

/// The position as `start:<container>` or `after:<member>`.
pub(crate) fn position_text(position: &Position) -> String {
    match position {
        Position::Start(id) => format!("start:{id}"),
        Position::After(Member::Feature(id)) => format!("after:{id}"),
        Position::After(Member::Container(id)) => format!("after:{id}"),
    }
}

pub(crate) fn definition_name(ir: &CadIr, id: &ProductDefinitionId) -> Option<String> {
    let definition = ir
        .model
        .product_definitions
        .iter()
        .find(|definition| &definition.id == id)?;
    definition.name().map(str::to_owned)
}

fn parameter_names(owners: &DesignIndex<'_>, record: &DesignParameter) -> Vec<String> {
    let Some(name) = record.name.as_ref().map(|name| name.as_str().to_owned()) else {
        return Vec::new();
    };
    let qualified = record
        .owner
        .as_ref()
        .and_then(|owner| owners.label(owner))
        .map(|owner| format!("{owner}.{name}"));
    std::iter::once(name).chain(qualified).collect()
}

pub(crate) fn value_in_unit(value: &ParameterValue, unit: Option<&Unit>) -> Option<f64> {
    let ParameterValue::Number(number) = value else {
        return None;
    };
    let Some(unit) = unit else {
        return Some(number.get());
    };
    let (factor, _) = unit.canonical()?;
    (factor.is_finite() && factor != 0.0).then(|| number.get() / factor)
}

fn rounded(value: f64) -> f64 {
    number(value).parse().unwrap_or(value)
}

pub(crate) fn value_text(value: &ParameterValue, unit: Option<&Unit>) -> String {
    match value {
        ParameterValue::Number(stated) => {
            number(value_in_unit(value, unit).unwrap_or_else(|| stated.get()))
        }
        ParameterValue::Integer(value) => value.to_string(),
        ParameterValue::Boolean(value) => value.to_string(),
        ParameterValue::Text(value) => value.clone(),
    }
}

pub(crate) fn value_json(value: &ParameterValue, unit: Option<&Unit>) -> serde_json::Value {
    match value {
        ParameterValue::Number(number) => {
            let shown = rounded(value_in_unit(value, unit).unwrap_or_else(|| number.get()));
            serde_json::Number::from_f64(shown)
                .map_or(serde_json::Value::Null, serde_json::Value::Number)
        }
        ParameterValue::Integer(value) => serde_json::Value::from(*value),
        ParameterValue::Boolean(value) => serde_json::Value::Bool(*value),
        ParameterValue::Text(value) => serde_json::Value::String(value.clone()),
    }
}

pub(crate) fn kind_text(kind: &ValueKind) -> String {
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

pub(crate) fn unit_quantity(unit: &Unit) -> Option<Quantity> {
    let mut exponents = [0_i8; 4];
    for factor in &unit.0 {
        let (_, quantity) = factor.symbol.canonical();
        let power = factor.power.get();
        for (total, exponent) in exponents.iter_mut().zip([
            quantity.length,
            quantity.mass,
            quantity.angle,
            quantity.time,
        ]) {
            *total = total.checked_add(exponent.checked_mul(power)?)?;
        }
    }
    let [length, mass, angle, time] = exponents;
    Some(Quantity::of(length, mass, angle, time))
}

pub(crate) fn driver_text(
    definition: &ParameterDefinition,
    expression: Option<&Expression>,
) -> &'static str {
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

pub(crate) fn operation_text(operation: &FeatureOperation) -> String {
    match operation {
        FeatureOperation::Stored { .. } => "stored".to_owned(),
        FeatureOperation::Unresolved { family, .. } => {
            format!("unresolved:{}", family_name(*family))
        }
        FeatureOperation::Native { kind, .. } => format!("native:{}", kind.as_str()),
        other => other
            .family()
            .map_or_else(|| "native".to_owned(), family_name),
    }
}

pub(crate) fn family_label(operation: &FeatureOperation) -> String {
    match operation {
        FeatureOperation::Native { .. } => "native".to_owned(),
        FeatureOperation::Stored { origin, .. } => match origin {
            StoredOrigin::Imported {} | StoredOrigin::Linked(_) => "import".to_owned(),
            StoredOrigin::Base {} | StoredOrigin::Snapshot {} => "stored".to_owned(),
        },
        FeatureOperation::Unresolved { family, .. } => family_name(*family),
        other => operation_text(other),
    }
}

fn family_name(family: OperationFamily) -> String {
    match cadmpeg_core::serde_erase::json::to_value(family) {
        Ok(serde_json::Value::String(name)) => name,
        _ => "native".to_owned(),
    }
}

pub(crate) fn expression_text(
    index: &DesignIndex<'_>,
    expression: &Expression,
) -> Result<String, ExprError> {
    match expression {
        Expression::Neutral(neutral) => {
            let wire = print(&neutral.0)?;
            Ok(substitute(&wire.text, &wire.refs, index))
        }
        Expression::Source { tokens, .. } => Ok(tokens
            .iter()
            .map(|token| match token {
                ExpressionToken::Text(text) => text.clone(),
                ExpressionToken::Reference(reference) => reference_label(index, reference),
            })
            .collect()),
    }
}

fn substitute(text: &str, refs: &[ParameterRef], design_index: &DesignIndex<'_>) -> String {
    let mut out = String::new();
    let mut index = 0_usize;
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
            let Some(end) = index.checked_add(special) else {
                break;
            };
            out.push_str(&text[index..end]);
            index = end;
            continue;
        }
        let Some(after_dollar) = index.checked_add(1_usize) else {
            break;
        };
        let tail = &text[after_dollar..];
        let digits = tail.bytes().take_while(u8::is_ascii_digit).count();
        if digits == 0 {
            out.push('$');
            index = after_dollar;
            continue;
        }
        let number = &tail[..digits];
        match number
            .parse::<usize>()
            .ok()
            .and_then(|at| refs.get(at))
            .map(|reference| reference_label(design_index, reference))
        {
            Some(name) => out.push_str(&name),
            None => {
                out.push('$');
                out.push_str(number);
            }
        }
        let Some(next) = after_dollar.checked_add(digits) else {
            break;
        };
        index = next;
    }
    out
}

fn quoted_end(text: &str, open: usize) -> usize {
    let Some(body_start) = open.checked_add(1_usize) else {
        return text.len();
    };
    let Some(body) = text.get(body_start..) else {
        return text.len();
    };
    let mut chars = body.char_indices();
    while let Some((offset, character)) = chars.next() {
        let Some(at) = body_start.checked_add(offset) else {
            return text.len();
        };
        if character == '\\' {
            if chars.next().is_none() {
                return text.len();
            }
            continue;
        }
        if character == '"' {
            let Some(end) = at.checked_add(character.len_utf8()) else {
                return text.len();
            };
            return end;
        }
    }
    text.len()
}

fn reference_label(index: &DesignIndex<'_>, reference: &ParameterRef) -> String {
    match &reference.target {
        RefTarget::Parameter(id) => index
            .parameter(id)
            .and_then(|record| record.name.as_ref())
            .map_or_else(|| id.as_str().to_owned(), |name| spell_name(name.as_str())),
        RefTarget::External { name, .. } => spell_name(name.as_str()),
    }
}

fn spell_name(name: &str) -> String {
    let mut chars = name.chars();
    let identifier = match chars.next() {
        Some(first) if first.is_ascii_alphabetic() || first == '_' => {
            chars.all(|character| character.is_ascii_alphanumeric() || character == '_')
        }
        _ => false,
    };
    if identifier {
        name.to_owned()
    } else {
        format!("\"{}\"", name.replace('\\', "\\\\").replace('"', "\\\""))
    }
}

fn select_from<'a, T>(
    items: &'a [T],
    selector: &Selector<'_>,
    request: &str,
    keep: impl FnMut(&&'a T) -> bool,
    candidate: impl FnMut(&'a T) -> Candidate,
) -> Result<&'a T, String> {
    let records: Vec<&'a T> = items.iter().filter(keep).collect();
    let candidates: Vec<Candidate> = records.iter().copied().map(candidate).collect();
    let index = select(selector, request, &candidates)?;
    Ok(records[index])
}

pub(crate) fn select_scope(
    ir: &CadIr,
    flag: &str,
    request: &str,
) -> Result<ProductDefinitionId, String> {
    let selector = Selector {
        kind: "scope",
        flag,
        listing: Some("cadmpeg query history FILE"),
    };
    select_from(
        &ir.design.scopes,
        &selector,
        request,
        |_| true,
        |scope| {
            let definition = ir
                .model
                .product_definitions
                .iter()
                .find(|definition| definition.id == scope.definition);
            Candidate::labeled(
                scope.definition.as_str(),
                definition.and_then(|definition| definition.label.clone()),
            )
            .with_aliases(definition.and_then(|definition| definition.source_name.clone()))
        },
    )
    .map(|scope| scope.definition.clone())
}

pub(crate) fn select_configuration<'a>(
    ir: &'a CadIr,
    flag: &str,
    request: &str,
    scope: Option<&ProductDefinitionId>,
) -> Result<&'a DesignConfiguration, String> {
    let selector = Selector {
        kind: "configuration",
        flag,
        listing: Some("cadmpeg query history FILE"),
    };
    select_from(
        &ir.design.configurations,
        &selector,
        request,
        |record| scope.is_none_or(|scope| &record.scope == scope),
        |record| {
            Candidate::labeled(
                record.id.as_str(),
                record.name.as_ref().map(|name| name.as_str().to_owned()),
            )
        },
    )
}

pub(crate) fn select_parameter(
    ir: &CadIr,
    flag: &str,
    request: &str,
    scope: Option<&ProductDefinitionId>,
) -> Result<ParameterId, String> {
    let owners = DesignIndex::new(ir);
    let selector = Selector {
        kind: "parameter",
        flag,
        listing: Some("cadmpeg query params FILE"),
    };
    select_from(
        &ir.design.parameters,
        &selector,
        request,
        |record| scope.is_none_or(|scope| &record.scope == scope),
        |record| {
            let mut names = parameter_names(&owners, record).into_iter();
            Candidate::labeled(record.id.as_str(), names.next()).with_aliases(names)
        },
    )
    .map(|record| record.id.clone())
}

pub(crate) fn select_feature(
    ir: &CadIr,
    dependencies: &DesignDependencies,
    flag: &str,
    request: &str,
    scope: Option<&ProductDefinitionId>,
) -> Result<FeatureId, String> {
    let selector = Selector {
        kind: "feature",
        flag,
        listing: Some("cadmpeg query features FILE"),
    };
    select_from(
        &ir.design.features,
        &selector,
        request,
        |feature| scope.is_none_or(|scope| dependencies.scope_of(&feature.id) == Some(scope)),
        |feature| Candidate::labeled(feature.id.as_str(), feature.name.clone()),
    )
    .map(|feature| feature.id.clone())
}

pub(crate) fn select_evaluation<'a>(
    ir: &'a CadIr,
    flag: &str,
    request: &str,
) -> Result<&'a Evaluation, String> {
    let selector = Selector {
        kind: "evaluation",
        flag,
        listing: Some("cadmpeg query history FILE"),
    };
    select_from(
        &ir.design.evaluations,
        &selector,
        request,
        |_| true,
        |evaluation| Candidate::id(evaluation.id.as_str()),
    )
}

#[cfg(test)]
mod tests {
    use cadmpeg_ir::design::dimension::{ParameterRef, RefTarget};
    use cadmpeg_ir::design::ids::ParameterId;
    use cadmpeg_ir::CadIr;

    use super::{substitute, DesignIndex};

    #[test]
    fn substitute_keeps_a_quoted_reference() {
        let parameter = ParameterId::try_from("test:query:parameter#w".to_owned()).unwrap();
        let reference = ParameterRef::new(RefTarget::Parameter(parameter));
        let text = r#"if($0 > 0[mm], "$0", "ok")"#;
        let ir = CadIr::empty();
        assert_eq!(
            substitute(text, &[reference], &DesignIndex::new(&ir)),
            r#"if(test:query:parameter#w > 0[mm], "$0", "ok")"#
        );
    }

    #[test]
    fn expression_text_returns_err_for_unprintable_neutral() {
        use cadmpeg_ir::design::expr::{Expression, Function, Neutral, Node};

        let ir = CadIr::empty();
        let unprintable = Expression::Neutral(Neutral(Node::Call {
            function: Function::Sin,
            args: Vec::new(),
        }));
        assert!(
            super::expression_text(&DesignIndex::new(&ir), &unprintable).is_err(),
            "unprintable neutral expression must return Err rather than empty string"
        );
    }
}
