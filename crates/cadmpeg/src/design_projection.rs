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
//! [`SIGNIFICANT_DIGITS`] significant digits.

use std::cell::OnceCell;
use std::collections::{BTreeMap, HashMap};

use cadmpeg_ir::attributes::SourceAttribute;
use cadmpeg_ir::design::configuration::DesignConfiguration;
use cadmpeg_ir::design::container::Container;
use cadmpeg_ir::design::dimension::{ParameterRef, RefTarget};
use cadmpeg_ir::design::edit::{ConfiguredFeature, DesignDependencies, EditError, HistoryEntry};
use cadmpeg_ir::design::evaluation::Evaluation;
use cadmpeg_ir::design::expr::{print, Expression, ExpressionToken};
use cadmpeg_ir::design::feature::{Feature, FeatureOperation, OperationFamily, StoredOrigin};
use cadmpeg_ir::design::ids::{ConfigurationId, ContainerId, FeatureId, ParameterId};
use cadmpeg_ir::design::parameter::{
    DesignParameter, ParameterDefinition, ParameterOwner, ParameterValue,
};
use cadmpeg_ir::design::units::{Quantity, Unit, ValueKind};
use cadmpeg_ir::ids::{AttributeId, ProductDefinitionId};
use cadmpeg_ir::CadIr;

use crate::selection::{select, Candidate, Selector};

/// Significant digits of a printed number.
pub(crate) const SIGNIFICANT_DIGITS: i32 = 12;

/// One scope resolved in one configuration.
pub(crate) struct ScopeProjection<'a> {
    /// The scope's definition label, or its source name.
    pub(crate) label: Option<String>,
    /// Parameters in display order: owner, then the owner's list position,
    /// then document order.
    pub(crate) parameters: Vec<ProjectedParameter<'a>>,
    /// Timeline features in timeline order.
    pub(crate) features: Vec<ProjectedFeature<'a>>,
}

/// One parameter with its expression and cache in the resolved configuration.
pub(crate) struct ProjectedParameter<'a> {
    pub(crate) record: &'a DesignParameter,
    /// The owner's name, where the owner has one.
    pub(crate) owner: Option<String>,
    /// The name that selects this parameter in its scope: the bare name
    /// where it is unique, else `owner.name` where that is unique.
    pub(crate) key: Option<String>,
    pub(crate) expression: Option<Expression>,
    pub(crate) value: Option<ParameterValue>,
    /// A configuration or an arrangement in force states the parameter.
    pub(crate) overridden: bool,
}

/// One timeline feature with its state in the resolved configuration.
pub(crate) struct ProjectedFeature<'a> {
    pub(crate) entry: HistoryEntry,
    pub(crate) feature: &'a Feature,
    /// The definition that an override states, where one does.
    configured: Option<ConfiguredFeature>,
    /// `None` where nothing states the suppression.
    pub(crate) suppressed: Option<bool>,
}

impl ProjectedFeature<'_> {
    /// The operation in force: an override's, else the feature's own.
    pub(crate) fn operation(&self) -> &FeatureOperation {
        self.configured
            .as_ref()
            .and_then(|state| state.definition.as_ref())
            .map_or(&self.feature.definition.operation, |definition| {
                &definition.operation
            })
    }

    /// The feature name, where it states a non-blank one.
    pub(crate) fn name(&self) -> Option<&str> {
        self.feature
            .name
            .as_deref()
            .map(str::trim)
            .filter(|name| !name.is_empty())
    }
}

/// Resolves `scope` of the document of `index` in `configuration`, or in its
/// base where it is `None`.
///
/// # Errors
///
/// Returns the [`EditError`] of the configured resolvers, and
/// [`EditError::UnknownFeature`] for a timeline feature the document does
/// not hold.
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
            configured,
        });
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
    let bare_counts = counts(bare.iter().flatten().copied());
    let qualified_counts = counts(qualified.iter().flatten().map(String::as_str));
    bare.iter()
        .zip(&qualified)
        .map(|(name, qualified)| {
            if let Some(name) = name.filter(|name| bare_counts.get(name) == Some(&1)) {
                return Some(name.to_owned());
            }
            qualified
                .as_ref()
                .filter(|qualified| qualified_counts.get(qualified.as_str()) == Some(&1))
                .filter(|qualified| !bare_counts.contains_key(qualified.as_str()))
                .cloned()
        })
        .collect()
}

fn counts<'a>(names: impl Iterator<Item = &'a str>) -> BTreeMap<&'a str, usize> {
    let mut counts = BTreeMap::new();
    for name in names {
        *counts.entry(name).or_insert(0_usize) += 1;
    }
    counts
}

fn base_expression(definition: &ParameterDefinition) -> Option<Expression> {
    match definition {
        ParameterDefinition::Expression(expression) => Some(expression.clone()),
        ParameterDefinition::Driven
        | ParameterDefinition::Assigned(_)
        | ParameterDefinition::Unset => None,
    }
}

/// The design records of a document by id. The first record of an id answers
/// for it. Each arena is indexed by its first lookup.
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
        self.parameters
            .get_or_init(|| first_by_id(&self.ir.design.parameters, |parameter| &parameter.id))
            .get(id)
            .copied()
    }

    fn feature(&self, id: &FeatureId) -> Option<&'a Feature> {
        self.features
            .get_or_init(|| first_by_id(&self.ir.design.features, |feature| &feature.id))
            .get(id)
            .copied()
    }

    /// The name that a feature states, blank or not.
    pub(crate) fn feature_name(&self, id: &FeatureId) -> Option<&'a str> {
        self.feature(id)?.name.as_deref()
    }

    /// The name of a parameter's owner: a feature, container, or attribute.
    fn label(&self, owner: &ParameterOwner) -> Option<String> {
        let raw = match owner {
            ParameterOwner::Feature(id) => self.feature_name(id),
            ParameterOwner::Container(id) => match self
                .containers
                .get_or_init(|| first_by_id(&self.ir.design.containers, Container::id))
                .get(id)?
            {
                Container::Ordered { name, .. } | Container::Unordered { name, .. } => {
                    name.as_deref()
                }
                Container::Unstated { .. } => None,
            },
            ParameterOwner::Attribute(id) => self
                .attributes
                .get_or_init(|| first_by_id(&self.ir.model.attributes, |attribute| &attribute.id))
                .get(id)
                .map(|attribute| attribute.name.as_str()),
        };
        raw.map(str::trim)
            .filter(|name| !name.is_empty())
            .map(str::to_owned)
    }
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

/// The definition's label, or its source name when it has no label. A blank
/// one counts as absent.
pub(crate) fn definition_name(ir: &CadIr, id: &ProductDefinitionId) -> Option<String> {
    let definition = ir
        .model
        .product_definitions
        .iter()
        .find(|definition| &definition.id == id)?;
    [&definition.label, &definition.source_name]
        .into_iter()
        .flatten()
        .find(|name| !name.trim().is_empty())
        .cloned()
}

/// The parameter names that select `record`: its name, and its owner-
/// qualified name where the owner has a name.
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

/// A value in `unit` where it is a number and the unit converts it.
pub(crate) fn value_in_unit(value: &ParameterValue, unit: Option<&Unit>) -> Option<f64> {
    let ParameterValue::Number(number) = value else {
        return None;
    };
    let factor = unit.map_or(Some(1.0), unit_factor)?;
    Some(number.get() / factor)
}

fn unit_factor(unit: &Unit) -> Option<f64> {
    let mut factor = 1.0_f64;
    for term in &unit.0 {
        let (scale, _) = term.symbol.canonical();
        factor *= scale.powi(i32::from(term.power.get()));
    }
    (factor.is_finite() && factor != 0.0).then_some(factor)
}

/// `value` rounded to [`SIGNIFICANT_DIGITS`] significant digits.
pub(crate) fn rounded(value: f64) -> f64 {
    number_text(value).parse().unwrap_or(value)
}

/// The decimal text of `value`, rounded to [`SIGNIFICANT_DIGITS`]
/// significant digits, with no trailing zeros.
pub(crate) fn number_text(value: f64) -> String {
    if !value.is_finite() {
        return value.to_string();
    }
    if value == 0.0 {
        return "0".to_owned();
    }
    let magnitude = value.abs().log10().floor();
    let decimals = (f64::from(SIGNIFICANT_DIGITS) - 1.0 - magnitude).clamp(0.0, 20.0);
    let Some(decimals) = cadmpeg_core::convert::truncate_f64_to_usize(decimals) else {
        return value.to_string();
    };
    let text = format!("{value:.decimals$}");
    let text = if text.contains('.') {
        text.trim_end_matches('0').trim_end_matches('.').to_owned()
    } else {
        text
    };
    if text == "-0" {
        "0".to_owned()
    } else {
        text
    }
}

/// A parameter value as text, numbers in `unit`.
pub(crate) fn value_text(value: &ParameterValue, unit: Option<&Unit>) -> String {
    match value {
        ParameterValue::Number(number) => {
            number_text(value_in_unit(value, unit).unwrap_or_else(|| number.get()))
        }
        ParameterValue::Integer(value) => value.to_string(),
        ParameterValue::Boolean(value) => value.to_string(),
        ParameterValue::Text(value) => value.clone(),
    }
}

/// A parameter value as JSON, numbers in `unit`.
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

/// The value kind's name: a quantity's name, or the kind.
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

/// The quantity a unit measures, where its exponents fit.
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

/// The driver of a parameter's value.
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

/// An operation's name: the typed kind, `unresolved:FAMILY`, or
/// `native:KIND`.
pub(crate) fn operation_text(operation: &FeatureOperation) -> String {
    match operation {
        FeatureOperation::Sketch(..) => "sketch".to_owned(),
        FeatureOperation::SpatialSketch(..) => "spatial_sketch".to_owned(),
        FeatureOperation::Spreadsheet(..) => "spreadsheet".to_owned(),
        FeatureOperation::Datum(..) => "datum".to_owned(),
        FeatureOperation::Extrude(..) => "extrude".to_owned(),
        FeatureOperation::Revolve(..) => "revolve".to_owned(),
        FeatureOperation::Sweep(..) => "sweep".to_owned(),
        FeatureOperation::HelicalSweep(..) => "helical_sweep".to_owned(),
        FeatureOperation::Rib(..) => "rib".to_owned(),
        FeatureOperation::Primitive(..) => "primitive".to_owned(),
        FeatureOperation::Loft(..) => "loft".to_owned(),
        FeatureOperation::Fillet(..) => "fillet".to_owned(),
        FeatureOperation::Chamfer(..) => "chamfer".to_owned(),
        FeatureOperation::Shell(..) => "shell".to_owned(),
        FeatureOperation::Draft(..) => "draft".to_owned(),
        FeatureOperation::Thicken(..) => "thicken".to_owned(),
        FeatureOperation::Offset(..) => "offset".to_owned(),
        FeatureOperation::Hole(..) => "hole".to_owned(),
        FeatureOperation::Thread(..) => "thread".to_owned(),
        FeatureOperation::Emboss(..) => "emboss".to_owned(),
        FeatureOperation::Dome(..) => "dome".to_owned(),
        FeatureOperation::Decal(..) => "decal".to_owned(),
        FeatureOperation::Pattern(..) => "pattern".to_owned(),
        FeatureOperation::TemplateInstance(..) => "template_instance".to_owned(),
        FeatureOperation::Combine(..) => "combine".to_owned(),
        FeatureOperation::Split(..) => "split".to_owned(),
        FeatureOperation::DeleteBodies(..) => "delete_bodies".to_owned(),
        FeatureOperation::ReverseBodies(..) => "reverse_bodies".to_owned(),
        FeatureOperation::Extract(..) => "extract".to_owned(),
        FeatureOperation::TransformBodies(..) => "transform_bodies".to_owned(),
        FeatureOperation::Flex(..) => "flex".to_owned(),
        FeatureOperation::MoveFaces(..) => "move_faces".to_owned(),
        FeatureOperation::DeleteFaces(..) => "delete_faces".to_owned(),
        FeatureOperation::ReplaceFaces(..) => "replace_faces".to_owned(),
        FeatureOperation::Graft(..) => "graft".to_owned(),
        FeatureOperation::Patch(..) => "patch".to_owned(),
        FeatureOperation::Knit(..) => "knit".to_owned(),
        FeatureOperation::Unsew(..) => "unsew".to_owned(),
        FeatureOperation::UnsewFaces(..) => "unsew_faces".to_owned(),
        FeatureOperation::Extend(..) => "extend".to_owned(),
        FeatureOperation::ImplicitSweep(..) => "implicit_sweep".to_owned(),
        FeatureOperation::BoundaryFill(..) => "boundary_fill".to_owned(),
        FeatureOperation::Curve(..) => "curve".to_owned(),
        FeatureOperation::Form(..) => "form".to_owned(),
        FeatureOperation::SheetMetal(..) => "sheet_metal".to_owned(),
        FeatureOperation::Mesh(..) => "mesh".to_owned(),
        FeatureOperation::Place(..) => "place".to_owned(),
        FeatureOperation::PlaceSet(..) => "place_set".to_owned(),
        FeatureOperation::Joint(..) => "joint".to_owned(),
        FeatureOperation::RigidGroup(..) => "rigid_group".to_owned(),
        FeatureOperation::ComponentPattern(..) => "component_pattern".to_owned(),
        FeatureOperation::MirrorComponents(..) => "mirror_components".to_owned(),
        FeatureOperation::MaterialRemoval => "material_removal".to_owned(),
        FeatureOperation::Stored { .. } => "stored".to_owned(),
        FeatureOperation::Unresolved { family, .. } => {
            format!("unresolved:{}", family_name(*family))
        }
        FeatureOperation::Native { kind, .. } => format!("native:{}", kind.as_str()),
    }
}

/// The operation family `diff --design` compares: the typed kind, the
/// unresolved family, `import`, `stored`, or `native`.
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

/// An expression with each reference replaced by the parameter name.
pub(crate) fn expression_text(ir: &CadIr, expression: &Expression) -> String {
    match expression {
        Expression::Neutral(neutral) => match print(&neutral.0) {
            Ok(wire) => substitute(&wire.text, &wire.refs, ir),
            Err(_) => String::new(),
        },
        Expression::Source { tokens, .. } => tokens
            .iter()
            .map(|token| match token {
                ExpressionToken::Text(text) => text.clone(),
                ExpressionToken::Reference(reference) => reference_label(ir, reference),
            })
            .collect(),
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
        match number
            .parse::<usize>()
            .ok()
            .and_then(|at| refs.get(at))
            .map(|reference| reference_label(ir, reference))
        {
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

/// Selects a scope by `request`: its label, else its source name.
///
/// # Errors
///
/// Returns the miss or ambiguity message of [`crate::selection`].
pub(crate) fn select_scope(
    ir: &CadIr,
    flag: &str,
    request: &str,
) -> Result<ProductDefinitionId, String> {
    let candidates: Vec<Candidate> = ir
        .design
        .scopes
        .iter()
        .map(|scope| {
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
        })
        .collect();
    let selector = Selector {
        kind: "scope",
        flag,
        listing: Some("cadmpeg query history FILE"),
    };
    let index = select(&selector, request, &candidates)?;
    Ok(ir.design.scopes[index].definition.clone())
}

/// Selects a configuration of `scope`, or of the document where `scope` is
/// `None`, by `request`: its name.
///
/// # Errors
///
/// Returns the miss or ambiguity message of [`crate::selection`].
pub(crate) fn select_configuration<'a>(
    ir: &'a CadIr,
    flag: &str,
    request: &str,
    scope: Option<&ProductDefinitionId>,
) -> Result<&'a DesignConfiguration, String> {
    let records: Vec<_> = ir
        .design
        .configurations
        .iter()
        .filter(|record| scope.is_none_or(|scope| &record.scope == scope))
        .collect();
    let candidates: Vec<Candidate> = records
        .iter()
        .map(|record| {
            Candidate::labeled(
                record.id.as_str(),
                record.name.as_ref().map(|name| name.as_str().to_owned()),
            )
        })
        .collect();
    let selector = Selector {
        kind: "configuration",
        flag,
        listing: Some("cadmpeg query history FILE"),
    };
    let index = select(&selector, request, &candidates)?;
    Ok(records[index])
}

/// Selects a parameter of `scope`, or of the document where `scope` is
/// `None`, by `request`: its name, else its owner-qualified name
/// `owner.name`, the name `diff --design` prints for a name its scope
/// repeats.
///
/// # Errors
///
/// Returns the miss or ambiguity message of [`crate::selection`].
pub(crate) fn select_parameter(
    ir: &CadIr,
    flag: &str,
    request: &str,
    scope: Option<&ProductDefinitionId>,
) -> Result<ParameterId, String> {
    let records: Vec<_> = ir
        .design
        .parameters
        .iter()
        .filter(|record| scope.is_none_or(|scope| &record.scope == scope))
        .collect();
    let owners = DesignIndex::new(ir);
    let candidates: Vec<Candidate> = records
        .iter()
        .map(|record| {
            let mut names = parameter_names(&owners, record).into_iter();
            Candidate::labeled(record.id.as_str(), names.next()).with_aliases(names)
        })
        .collect();
    let selector = Selector {
        kind: "parameter",
        flag,
        listing: Some("cadmpeg query params FILE"),
    };
    let index = select(&selector, request, &candidates)?;
    Ok(records[index].id.clone())
}

/// Selects a timeline feature of `scope`, or of the document where `scope`
/// is `None`, by `request`: its name.
///
/// # Errors
///
/// Returns the miss or ambiguity message of [`crate::selection`].
pub(crate) fn select_feature(
    ir: &CadIr,
    dependencies: &DesignDependencies,
    flag: &str,
    request: &str,
    scope: Option<&ProductDefinitionId>,
) -> Result<FeatureId, String> {
    let records: Vec<&Feature> = ir
        .design
        .features
        .iter()
        .filter(|feature| {
            scope.is_none_or(|scope| dependencies.scope_of(&feature.id) == Some(scope))
        })
        .collect();
    let candidates: Vec<Candidate> = records
        .iter()
        .map(|feature| Candidate::labeled(feature.id.as_str(), feature.name.clone()))
        .collect();
    let selector = Selector {
        kind: "feature",
        flag,
        listing: Some("cadmpeg query features FILE"),
    };
    let index = select(&selector, request, &candidates)?;
    Ok(records[index].id.clone())
}

/// Selects an evaluation by `request`: its id or a unique id suffix.
///
/// # Errors
///
/// Returns the miss or ambiguity message of [`crate::selection`].
pub(crate) fn select_evaluation<'a>(
    ir: &'a CadIr,
    flag: &str,
    request: &str,
) -> Result<&'a Evaluation, String> {
    let candidates: Vec<Candidate> = ir
        .design
        .evaluations
        .iter()
        .map(|evaluation| Candidate::id(evaluation.id.as_str()))
        .collect();
    let selector = Selector {
        kind: "evaluation",
        flag,
        listing: Some("cadmpeg query history FILE"),
    };
    let index = select(&selector, request, &candidates)?;
    Ok(&ir.design.evaluations[index])
}

#[cfg(test)]
mod tests {
    use cadmpeg_ir::design::dimension::{ParameterRef, RefTarget};
    use cadmpeg_ir::design::ids::ParameterId;
    use cadmpeg_ir::ids::ProductDefinitionId;
    use cadmpeg_ir::products::{ProductDefinition, Storage};
    use cadmpeg_ir::CadIr;

    use super::{definition_name, number_text, substitute};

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

    #[test]
    fn numbers_print_twelve_significant_digits() {
        assert_eq!(number_text(-6.000_000_000_000_001), "-6");
        assert_eq!(number_text(3.600_000_000_000_000_5), "3.6");
        assert_eq!(number_text(20.0), "20");
        assert_eq!(number_text(0.1 + 0.2), "0.3");
        assert_eq!(number_text(1.0e-7), "0.0000001");
        assert_eq!(number_text(123_456_789.123_456), "123456789.123");
        assert_eq!(number_text(-0.0), "0");
    }

    #[test]
    fn a_blank_definition_label_is_no_name() {
        let id = ProductDefinitionId::try_from("test:query:definition#part".to_owned()).unwrap();
        let named = |label: Option<&str>, source_name: Option<&str>| {
            let mut definition = ProductDefinition::new(id.clone(), Storage::Embedded);
            definition.label = label.map(str::to_owned);
            definition.source_name = source_name.map(str::to_owned);
            let mut ir = CadIr::empty();
            ir.model.product_definitions.push(definition);
            definition_name(&ir, &id)
        };
        assert_eq!(
            named(Some("Bracket"), Some("p1")).as_deref(),
            Some("Bracket")
        );
        assert_eq!(named(None, Some("p1")).as_deref(), Some("p1"));
        assert_eq!(named(Some(" "), Some("p1")).as_deref(), Some("p1"));
        assert_eq!(named(Some(""), None), None);
        assert_eq!(named(None, Some(" ")), None);
    }
}
