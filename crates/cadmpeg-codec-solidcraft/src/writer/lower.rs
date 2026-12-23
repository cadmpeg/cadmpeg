// SPDX-License-Identifier: Apache-2.0
//! Lower a design scope to the records used by the `SolidCraft` writer.

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_core::decode::{u64_from_index, ResourceLimits};
use cadmpeg_core::CodecError;
use cadmpeg_ir::codec::write::{parameter_flattened, parameter_renamed};
use cadmpeg_ir::design::container::{Container, Rollback};
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::edit::state_view::ResolvedState;
use cadmpeg_ir::design::edit::{cache_value, ConfiguredFeature, ConfiguredParameter};
use cadmpeg_ir::design::evaluation::{EvaluationStatus, StateBase};
use cadmpeg_ir::design::feature::{Feature, FeatureOperation};
use cadmpeg_ir::design::ids::{ConfigurationId, ContainerId, FeatureId, ParameterId, SketchId};
use cadmpeg_ir::design::parameter::{DesignParameter, ParameterDefinition, ParameterValue};
use cadmpeg_ir::design::refs::{Evaluated, Member, Position};
use cadmpeg_ir::design::units::{UnitSymbol, ValueKind};
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::ids::{BodyId, ProductDefinitionId};

use super::expr::{self, Names};

/// The frame `SolidCraft` builds for an emitted plane: origin, in-plane x, normal.
///
/// `flipped` keeps `x_axis` and negates the normal. An offset moves the origin
/// along the base normal and leaves both axes alone.
#[derive(Clone, Copy)]
pub(super) struct PlaneFrame {
    pub origin: [f64; 3],
    pub x_axis: [f64; 3],
    pub normal: [f64; 3],
}

pub(super) struct SplitFaceMeta {
    pub target_id: u64,
    pub body: String,
    pub plane_origin: [f64; 3],
    pub plane_normal: [f64; 3],
    pub faces: Vec<String>,
}

#[derive(Default)]
pub(super) struct Lineage {
    pub body_counter: u64,
    pub active_bodies: Vec<String>,
    pub feature_bodies: BTreeMap<FeatureId, String>,
    pub body_ids: BTreeMap<BodyId, String>,
    pub datum_planes: BTreeMap<FeatureId, u64>,
    pub datum_plane_frames: BTreeMap<FeatureId, PlaneFrame>,
    pub splits: BTreeMap<FeatureId, SplitFaceMeta>,
    pub losses: RefCell<Vec<cadmpeg_ir::report::loss::LossNote>>,
    pub sketch_frames: BTreeMap<SketchId, ([f64; 3], [f64; 3])>,
    pub producers: BTreeMap<FeatureId, ProducerMeta>,
    /// Only emitted parameters have names. A missing binding must fail at
    /// the consuming feature so the builder can try a stored-state cut.
    pub parameters: Names,
    pub features: BTreeMap<FeatureId, u64>,
    pub sketches: BTreeMap<SketchId, super::sketch::SketchEntityMap>,
    /// Bodies whose topology after an operation is not tracked, so a later
    /// feature cannot use them as a target, a tool, a face anchor, or an edge.
    pub unavailable_bodies: BTreeSet<String>,
    /// Features whose bodies, faces, or edges a later feature cannot reference.
    pub unavailable_features: BTreeSet<FeatureId>,
    /// A pattern allocated a number of bodies this writer cannot count, so a
    /// later `new_body` cannot choose the next `BodyN`.
    pub body_counter_unavailable: bool,
    /// A pattern allocated bodies this writer does not list in `active_bodies`.
    /// A later pick must not fall back to the one body that is still listed.
    pub has_untracked_bodies: bool,
    /// A feature that the writer left out made or changed a body, so the one
    /// body in `active_bodies` can be another than an unread pick means.
    pub omits_bodies: bool,
    /// Bodies each feature modifies, when the writer recorded them.
    pub feature_targets: BTreeMap<FeatureId, Vec<String>>,
}

pub(super) enum ProducerMeta {
    Extrude {
        target_id: u64,
        sketch: SketchId,
        body: String,
        plane_origin: [f64; 3],
        plane_normal: [f64; 3],
        reversed: bool,
        symmetric: bool,
        start_offset: bool,
        two_sided: bool,
    },
    PrimitiveBox {
        target_id: u64,
        body: String,
        corner: [f64; 3],
        size: Option<[f64; 3]>,
    },
    PrimitiveCylinder {
        target_id: u64,
        body: String,
        base: [f64; 3],
        axis: [f64; 3],
    },
}

impl ProducerMeta {
    fn body(&self) -> &str {
        match self {
            Self::Extrude { body, .. }
            | Self::PrimitiveBox { body, .. }
            | Self::PrimitiveCylinder { body, .. } => body,
        }
    }
}

impl Lineage {
    pub(super) fn require_body(&self, body: &str) -> Result<(), CodecError> {
        if self.unavailable_bodies.contains(body) {
            Err(refuse(format!(
                "SolidCraft body {body} lineage is unavailable"
            )))
        } else {
            Ok(())
        }
    }

    fn feature_body_name(&self, feature: &FeatureId) -> Option<&str> {
        self.feature_bodies
            .get(feature)
            .map(String::as_str)
            .or_else(|| self.splits.get(feature).map(|split| split.body.as_str()))
            .or_else(|| {
                self.feature_targets
                    .get(feature)
                    .and_then(|targets| targets.first().map(String::as_str))
            })
            .or_else(|| self.producers.get(feature).map(ProducerMeta::body))
    }

    pub(super) fn require_feature(&self, feature: &FeatureId) -> Result<(), CodecError> {
        if !self.unavailable_features.contains(feature) {
            return Ok(());
        }
        let message = match self.feature_body_name(feature) {
            Some(body) => {
                format!("SolidCraft feature {feature} on body {body} lineage is unavailable")
            }
            None => format!("SolidCraft feature {feature} lineage is unavailable"),
        };
        Err(refuse(message))
    }

    /// The body and every feature that produces or modifies it are unavailable.
    pub(super) fn seal_body(&mut self, body: &str) {
        if !self.unavailable_bodies.insert(body.to_owned()) {
            return;
        }
        let marked: Vec<FeatureId> = self
            .feature_bodies
            .iter()
            .filter(|(_, name)| name.as_str() == body)
            .map(|(id, _)| id.clone())
            .chain(
                self.feature_targets
                    .iter()
                    .filter(|(_, targets)| targets.iter().any(|target| target == body))
                    .map(|(id, _)| id.clone()),
            )
            .chain(
                self.splits
                    .iter()
                    .filter(|(_, split)| split.body == body)
                    .map(|(id, _)| id.clone()),
            )
            .chain(
                self.producers
                    .iter()
                    .filter(|(_, meta)| meta.body() == body)
                    .map(|(id, _)| id.clone()),
            )
            .collect();
        self.unavailable_features.extend(marked);
    }

    /// The one active body, when the active set is exactly that body and it
    /// can still be referenced. A mixed set is not one body. Copies a pattern
    /// allocated without recording them are not that body either.
    pub(super) fn sole_active_body(&self) -> Result<Option<&String>, CodecError> {
        if self.has_untracked_bodies {
            return Err(refuse(
                "SolidCraft body set is untracked after a pattern that allocates bodies",
            ));
        }
        if self.active_bodies.len() <= 1 {
            self.refuse_omitted_candidate()?;
        }
        let [body] = self.active_bodies.as_slice() else {
            return Ok(None);
        };
        self.require_body(body)?;
        Ok(Some(body))
    }

    /// An unread body can be one that the writer left out.
    pub(super) fn refuse_omitted_candidate(&self) -> Result<(), CodecError> {
        if self.omits_bodies {
            return Err(refuse(
                "the target body is unread and an omitted component has a body that it can be",
            ));
        }
        Ok(())
    }

    /// An emitted feature that does not name its bodies. `SolidCraft` then
    /// applies it to every overlapping body, including one this writer has
    /// sealed or has not counted.
    pub(super) fn refuse_untargeted(&self) -> Result<(), CodecError> {
        if self.unavailable_bodies.is_empty() && !self.has_untracked_bodies {
            return Ok(());
        }
        Err(refuse(
            "SolidCraft untargeted feature cannot choose a body while another body's lineage is unavailable",
        ))
    }
}

#[derive(Clone)]
pub(super) struct LoweredParameter {
    pub name: String,
    pub expression: String,
    pub unit: Option<&'static str>,
}

#[derive(Clone)]
pub(super) struct LoweredFeature {
    pub feature: Feature,
    pub id: u64,
    pub suppressed: bool,
    pub rolled_back: bool,
}

pub(super) struct LoweredDesign {
    pub scope: Option<ProductDefinitionId>,
    pub configuration: Option<ConfigurationId>,
    pub lineage: Lineage,
    pub parameters: Vec<LoweredParameter>,
    pub features: Vec<LoweredFeature>,
}

fn refuse(message: impl Into<String>) -> CodecError {
    CodecError::NotImplemented(message.into())
}

fn identifier(name: &str) -> String {
    let mut result = String::new();
    for c in name.chars() {
        result.push(if c.is_ascii_alphanumeric() || c == '_' {
            c
        } else {
            '_'
        });
    }
    if !result.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_')
        || matches!(result.as_str(), "pi" | "PI")
    {
        result.insert(0, '_');
    }
    result
}

fn parameter_names(parameters: &[&DesignParameter], names: &mut Names) -> Names {
    let mut original_names = Names::new();
    let mut used = BTreeSet::new();
    for parameter in parameters {
        let base = match &parameter.name {
            Some(name) => {
                original_names.insert(parameter.id.clone(), name.as_str().to_owned());
                identifier(name.as_str())
            }
            None => "parameter".to_owned(),
        };
        let mut name = base.clone();
        let mut suffix = 2_u64;
        while !used.insert(name.clone()) {
            name = format!("{base}_{suffix}");
            suffix += 1;
        }
        names.insert(parameter.id.clone(), name);
    }
    original_names
}

enum Binding {
    Formula { text: String, measured: bool },
    Cached(String),
    Unavailable,
}

fn cached_literal(
    parameter: &DesignParameter,
    state: Option<&ConfiguredParameter>,
) -> Option<String> {
    if matches!(parameter.definition, ParameterDefinition::Unset) {
        return None;
    }
    let cache = match state {
        Some(state) => state.value.as_ref()?,
        None => parameter.value.as_ref()?,
    };
    let value = cache_value(parameter.kind.as_ref()?, cache)?;
    expr::literal(&value, super::parameter_unit(parameter))
}

/// Resolve the full set of names before translating forward references.
/// A measure inside a base expression is not a configured parameter cache.
pub(super) fn lower_parameters(
    mut parameters: Vec<&DesignParameter>,
    configured: &BTreeMap<ParameterId, ConfiguredParameter>,
    base: bool,
    lineage: &mut Lineage,
) -> Vec<LoweredParameter> {
    let losses = lineage.losses.get_mut();
    parameters.retain(|parameter| {
        if parameter.kind != Some(ValueKind::Text) {
            return true;
        }
        losses.push(
            crate::loss::SolidcraftLossCode::WriterTextParameterOmitted.note(format!(
                "The writer omits parameter {}. The parameter value is text.",
                parameter.id
            )),
        );
        false
    });
    let original_names = parameter_names(&parameters, &mut lineage.parameters);
    let mut dependents = BTreeMap::<ParameterId, Vec<usize>>::new();
    let mut pending = Vec::new();
    let mut bindings = Vec::new();
    for (index, parameter) in parameters.iter().enumerate() {
        let expression = match configured.get(&parameter.id) {
            Some(state) => state.expression.as_ref(),
            None => match &parameter.definition {
                ParameterDefinition::Expression(expression) => Some(expression),
                _ => None,
            },
        };
        let result = expression
            .ok_or_else(|| "no expression".to_owned())
            .and_then(|expression| {
                expr::translate(expression, &lineage.parameters, &original_names, base)
            });
        match result {
            Ok(rendered) => {
                for id in rendered.reads {
                    dependents.entry(id).or_default().push(index);
                }
                bindings.push(Binding::Formula {
                    text: rendered.text,
                    measured: rendered.flattened_measure,
                });
            }
            Err(reason) => {
                pending.push((index, reason));
                bindings.push(Binding::Unavailable);
            }
        }
    }

    // Stop at the nearest usable cache. Only an omitted parameter invalidates
    // the expressions that read it, including forward references.
    let mut flattened = Vec::new();
    let mut omitted = Vec::new();
    while let Some((index, reason)) = pending.pop() {
        let parameter = parameters[index];
        let entry = format!("{} ({reason})", parameter.id);
        if let Some(literal) = cached_literal(parameter, configured.get(&parameter.id)) {
            flattened.push(entry);
            bindings[index] = Binding::Cached(literal);
        } else {
            omitted.push(entry);
            lineage.parameters.remove(&parameter.id);
            for reader in dependents.remove(&parameter.id).unwrap_or_default() {
                if matches!(bindings[reader], Binding::Formula { .. }) {
                    bindings[reader] = Binding::Unavailable;
                    pending.push((reader, format!("reads omitted parameter {}", parameter.id)));
                }
            }
        }
    }
    losses.extend(parameter_flattened(
        "SolidCraft",
        "writes cached values for parameters",
        flattened,
    ));
    losses.extend(parameter_flattened(
        "SolidCraft",
        "omits parameters without a writable expression or usable cache",
        omitted,
    ));
    let mut measures = Vec::new();
    let mut renamed = Vec::new();
    let mut lowered = Vec::new();
    for (parameter, binding) in parameters.iter().zip(bindings) {
        let expression = match binding {
            Binding::Formula { text, measured } => {
                if measured {
                    measures.push(parameter.id.to_string());
                }
                text
            }
            Binding::Cached(text) => text,
            Binding::Unavailable => continue,
        };
        let name = lineage.parameters[&parameter.id].clone();
        let original = original_names.get(&parameter.id).map(String::as_str);
        if original != Some(name.as_str()) {
            renamed.push(format!(
                "{}: {} -> {name}",
                parameter.id,
                original.unwrap_or("<unnamed>")
            ));
        }
        lowered.push(LoweredParameter {
            name,
            expression,
            unit: super::parameter_unit(parameter).map(UnitSymbol::name),
        });
    }
    losses.extend(parameter_flattened(
        "SolidCraft",
        "replaces measures with cached literals in parameters",
        measures,
    ));
    losses.extend(parameter_renamed(
        "SolidCraft",
        "renames parameters",
        renamed,
    ));
    lowered
}

fn walk(
    ir: &CadIr,
    states: &BTreeMap<FeatureId, ConfiguredFeature>,
    id: &ContainerId,
    rolled: bool,
    seen: &mut BTreeSet<ContainerId>,
    out: &mut Vec<(FeatureId, bool)>,
) -> Result<(), CodecError> {
    if !seen.insert(id.clone()) {
        return Err(refuse("a container is repeated or cyclic"));
    }
    let container = ir
        .design
        .containers
        .iter()
        .find(|c| c.id() == id)
        .ok_or_else(|| refuse("a container is missing"))?;
    if let Container::Unordered { members, .. } = container {
        for member in members {
            let Member::Feature(id) = member else {
                return Err(refuse(
                    "an unordered container has no SolidCraft timeline order",
                ));
            };
            let feature = ir
                .design
                .features
                .iter()
                .find(|feature| &feature.id == id)
                .ok_or_else(|| refuse("a feature is missing"))?;
            let definition = states
                .get(id)
                .and_then(|state| state.definition.as_ref())
                .unwrap_or(&feature.definition);
            if !matches!(
                definition.operation,
                FeatureOperation::Sketch(_)
                    | FeatureOperation::Datum(_)
                    | FeatureOperation::Spreadsheet(_)
                    | FeatureOperation::Joint(_)
            ) {
                return Err(refuse(
                    "an unordered container has no SolidCraft timeline order",
                ));
            }
            out.push((id.clone(), rolled));
        }
        return Ok(());
    }
    let Container::Ordered {
        members, rollback, ..
    } = container
    else {
        return Err(refuse(
            "an unordered container has no SolidCraft timeline order",
        ));
    };
    let mut past = rolled;
    for member in members {
        if matches!(rollback, Some(Rollback::Before(at)) if at == member) {
            past = true;
        }
        match member {
            Member::Feature(id) => out.push((id.clone(), past)),
            Member::Container(id) => walk(ir, states, id, past, seen, out)?,
        }
    }
    Ok(())
}

fn scope_has_features(ir: &CadIr, scope: &cadmpeg_ir::design::scope::DesignScope) -> bool {
    let mut pending = scope.roots.clone();
    let mut seen = BTreeSet::new();
    while let Some(id) = pending.pop() {
        if !seen.insert(id.clone()) {
            continue;
        }
        let Some(container) = ir.design.containers.iter().find(|c| c.id() == &id) else {
            continue;
        };
        match container {
            Container::Ordered { members, .. } => {
                for member in members {
                    match member {
                        Member::Feature(_) => return true,
                        Member::Container(id) => pending.push(id.clone()),
                    }
                }
            }
            Container::Unordered { members, .. } | Container::Unstated { members, .. } => {
                for member in members {
                    match member {
                        Member::Feature(_) => return true,
                        Member::Container(id) => pending.push(id.clone()),
                    }
                }
            }
        }
    }
    false
}

pub(super) fn lower(ir: &CadIr) -> Result<LoweredDesign, CodecError> {
    let root = ir.model.product_definitions.iter().find(|d| d.is_root());
    if ir.design.scopes.len() > 1 {
        for scope in &ir.design.scopes {
            if root.is_some_and(|root| scope.definition == root.id) {
                continue;
            }
            if scope_has_features(ir, scope)
                || ir
                    .design
                    .parameters
                    .iter()
                    .any(|parameter| parameter.scope == scope.definition)
            {
                return Err(refuse(
                    "features or parameters in a non-root product scope are unsupported",
                ));
            }
        }
    }
    let scope = root
        .and_then(|root| ir.design.scopes.iter().find(|s| s.definition == root.id))
        .or_else(|| (ir.design.scopes.len() == 1).then(|| &ir.design.scopes[0]));
    let (configured, states) = match scope {
        Some(s) => (
            ir.configured_parameters(&s.definition, s.active_configuration.as_ref())
                .map_err(|e| refuse(e.to_string()))?,
            ir.configured_feature_states(&s.definition, s.active_configuration.as_ref())
                .map_err(|e| refuse(e.to_string()))?,
        ),
        None => (BTreeMap::new(), BTreeMap::new()),
    };
    let mut lineage = Lineage::default();
    let parameters = ir
        .design
        .parameters
        .iter()
        .filter(|p| scope.is_none_or(|s| p.scope == s.definition))
        .collect();
    let base =
        scope.is_none_or(|s| s.active_configuration.is_none() && s.active_arrangements.is_empty());
    let lowered_parameters = lower_parameters(parameters, &configured, base, &mut lineage);
    let mut order = Vec::new();
    let mut seen = BTreeSet::new();
    if let Some(scope) = scope {
        for root in &scope.roots {
            walk(ir, &states, root, false, &mut seen, &mut order)?;
        }
    } else {
        for feature in &ir.design.features {
            order.push((feature.id.clone(), false));
        }
    }
    let mut features = Vec::new();
    for (id, rolled_back) in order {
        let mut feature = ir
            .design
            .features
            .iter()
            .find(|f| f.id == id)
            .cloned()
            .ok_or_else(|| refuse("a feature is missing"))?;
        let suppressed = if scope.is_some() {
            let state = states
                .get(&id)
                .ok_or_else(|| refuse("a configured feature is missing"))?;
            if let Some(definition) = &state.definition {
                feature.definition = definition.clone();
            }
            match state.suppressed {
                Some(suppressed) => suppressed,
                None if feature.suppressed.is_none() => false,
                None => return Err(refuse(format!("feature {id} has unresolved suppression"))),
            }
        } else {
            match &feature.suppressed {
                None => false,
                Some(Dimension::Literal(value)) => *value,
                Some(Dimension::Parameter(id) | Dimension::Negated(id)) => {
                    let negated = matches!(feature.suppressed, Some(Dimension::Negated(_)));
                    match ir
                        .design
                        .parameters
                        .iter()
                        .find(|p| &p.id == id)
                        .and_then(|p| p.value.as_ref())
                    {
                        Some(ParameterValue::Boolean(value)) => *value != negated,
                        _ => return Err(refuse("a feature has unresolved suppression")),
                    }
                }
            }
        };
        if let Some(Dimension::Parameter(parameter) | Dimension::Negated(parameter)) =
            &feature.suppressed
        {
            lineage.losses.get_mut().extend(parameter_flattened(
                "SolidCraft",
                "writes fixed suppression for parameter and feature",
                [format!("{parameter} -> {id}")],
            ));
        }
        let target = u64_from_index(features.len()) + 1;
        lineage.features.insert(id, target);
        features.push(LoweredFeature {
            feature,
            id: target,
            suppressed,
            rolled_back,
        });
    }
    Ok(LoweredDesign {
        scope: scope.map(|s| s.definition.clone()),
        configuration: scope.and_then(|s| s.active_configuration.clone()),
        lineage,
        parameters: lowered_parameters,
        features,
    })
}

/// The stored state at `position`, whatever its status, for the identity of
/// its bodies: a parameter edit marks the state stale and leaves the body
/// that each record names, and the picks resolved against it, unchanged.
pub(super) fn identity_state(
    ir: &CadIr,
    scope: &ProductDefinitionId,
    configuration: Option<&ConfigurationId>,
    position: &Position,
) -> Option<ResolvedState> {
    let evaluation = ir.design.evaluations.iter().find(|e| {
        &e.scope == scope
            && e.configuration.as_ref() == configuration
            && e.of == Evaluated::State(position.clone())
    })?;
    ir.resolved_evaluation_state(&evaluation.id, &ResourceLimits::default())
        .ok()
}

pub(super) fn admit_state(
    ir: &CadIr,
    scope: &ProductDefinitionId,
    configuration: Option<&ConfigurationId>,
    position: &Position,
    limits: &ResourceLimits,
) -> Option<ResolvedState> {
    let evaluation = ir.design.evaluations.iter().find(|e| {
        &e.scope == scope
            && e.configuration.as_ref() == configuration
            && e.of == Evaluated::State(position.clone())
            && e.status == EvaluationStatus::Current
    })?;
    let mut next = evaluation;
    let mut seen = BTreeSet::new();
    loop {
        if next.scope != *scope
            || next.configuration.as_ref() != configuration
            || next.status != EvaluationStatus::Current
            || !seen.insert(&next.id)
            || u64_from_index(seen.len()) > limits.max_state_chain_depth
        {
            return None;
        }
        match &next.content.as_ref()?.base {
            StateBase::Empty => break,
            StateBase::Evaluation(id) => {
                next = ir.design.evaluations.iter().find(|e| &e.id == id)?;
            }
            StateBase::Current(at) => {
                let current = ir
                    .design
                    .scopes
                    .iter()
                    .find(|s| {
                        &s.definition == scope && s.active_configuration.as_ref() == configuration
                    })?
                    .current
                    .iter()
                    .find(|s| &s.at == at)?;
                if current.status != EvaluationStatus::Current {
                    return None;
                }
                break;
            }
        }
    }
    ir.resolved_evaluation_state(&evaluation.id, limits).ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use cadmpeg_core::decode::DecodeDepth;
    use cadmpeg_core::text::NonBlankString;
    use cadmpeg_ir::codec::{Codec, DecodeOptions};
    use cadmpeg_ir::design::configuration::{
        Arrangement, DesignConfiguration, FeatureStateOverride, Overrides, ParameterOverride,
    };
    use cadmpeg_ir::design::container::UnorderedKind;
    use cadmpeg_ir::design::dimension::{ParameterRef, RefTarget};
    use cadmpeg_ir::design::evaluation::{Evaluation, StateContent, StateDelta};
    use cadmpeg_ir::design::expr::{
        parse, Expression, ExpressionDialect, ExpressionToken, Measure, MeasureKind, MeasureTarget,
        Neutral, Node,
    };
    use cadmpeg_ir::design::ids::{ArrangementId, EvaluationId};
    use cadmpeg_ir::design::units::{Quantity, Unit, UnitFactor};
    use cadmpeg_ir::report::Severity;
    use cadmpeg_ir::scalar::FiniteReal;
    use cadmpeg_test_support::EditableDecodeResult;
    use std::io::Cursor;
    use std::num::NonZeroI8;

    fn ir() -> CadIr {
        let document = crate::test_support::box_document("solidcraft/87");
        let bytes = serde_json::to_vec(&document).unwrap();
        let options = DecodeOptions {
            demand: DecodeDepth::Design.into(),
            ..DecodeOptions::default()
        };
        let result = crate::SolidcraftCodec
            .decode(&mut Cursor::new(bytes), &options)
            .unwrap();
        EditableDecodeResult::from(result).ir().clone()
    }

    fn expression(text: &str) -> Expression {
        Expression::Source {
            dialect: ExpressionDialect::Native(
                cadmpeg_core::text::NonBlankString::new("solidcraft").unwrap(),
            ),
            tokens: vec![ExpressionToken::Text(text.into())],
            unplaced: Vec::new(),
        }
    }

    fn opaque() -> Expression {
        Expression::Source {
            dialect: ExpressionDialect::Native(NonBlankString::new("other").unwrap()),
            tokens: vec![ExpressionToken::Text("w * 3".into())],
            unplaced: Vec::new(),
        }
    }

    fn reference(id: &ParameterId) -> ParameterRef {
        ParameterRef {
            target: RefTarget::Parameter(id.clone()),
            through: None,
        }
    }

    fn number(value: f64) -> ParameterValue {
        ParameterValue::Number(FiniteReal::new(value).unwrap())
    }

    fn assert_unavailable(lowered: &LoweredDesign, id: &ParameterId) {
        assert!(!lowered.lineage.parameters.contains_key(id));
        assert!(lowered.lineage.losses.borrow().iter().any(|note| {
            note.code.to_string() == "export/parameter.flattened"
                && note.severity == Severity::Warning
                && note.message.contains(id.as_str())
        }));
        let bound = Dimension::<f64>::Parameter(id.clone());
        let error =
            expr::dimension(Some(&bound), &lowered.lineage.parameters, |n| n, " mm").unwrap_err();
        assert!(error.to_string().contains(id.as_str()));
    }

    #[test]
    fn driven_parameter_uses_numeric_cache() {
        let mut ir = ir();
        let parameter = &mut ir.design.parameters[0];
        parameter.definition = ParameterDefinition::Driven;
        parameter.kind = Some(ValueKind::Quantity(Quantity::LENGTH));
        parameter.unit = None;
        parameter.value = Some(ParameterValue::Number(FiniteReal::new(10.0).unwrap()));
        let lowered = lower(&ir).unwrap();
        assert_eq!(lowered.parameters[0].expression, "10 mm");
        assert_eq!(lowered.parameters[0].unit, Some("mm"));

        ir.design.parameters[0].unit = Some(Unit(vec![UnitFactor {
            symbol: UnitSymbol::In,
            power: NonZeroI8::new(1).unwrap(),
        }]));
        ir.design.parameters[0].value = Some(number(3.0));
        let lowered = lower(&ir).unwrap();
        assert_eq!(
            lowered.parameters[0].expression,
            format!("{} in", 3.0 / 25.4)
        );
        assert_eq!(lowered.parameters[0].unit, Some("in"));
        assert!(lowered.lineage.losses.borrow().iter().any(|note| {
            note.code.to_string() == "export/parameter.flattened"
                && note.message.contains(ir.design.parameters[0].id.as_str())
        }));
        ir.design.parameters[0].value = None;
        assert_unavailable(&lower(&ir).unwrap(), &ir.design.parameters[0].id);
        ir.design.parameters[0].value = Some(ParameterValue::Text("ten".into()));
        assert_unavailable(&lower(&ir).unwrap(), &ir.design.parameters[0].id);
    }

    #[test]
    fn a_text_parameter_is_omitted_and_a_numeric_reference_is_refused() {
        let mut document = ir();
        let mut text = document.design.parameters[0].clone();
        text.id = "test:lower:parameter#text".try_into().unwrap();
        text.name = cadmpeg_core::text::NonBlankString::new("sketch_text");
        text.kind = Some(ValueKind::Text);
        text.definition = ParameterDefinition::Driven;
        text.value = Some(ParameterValue::Text("pathtext".into()));
        document.design.parameters.push(text.clone());

        let lowered = lower(&document).unwrap();
        assert!(lowered
            .parameters
            .iter()
            .all(|parameter| parameter.name != "sketch_text"));
        assert!(lowered.lineage.losses.borrow().iter().any(|loss| {
            loss.code == crate::loss::SolidcraftLossCode::WriterTextParameterOmitted.kind()
                && loss.message.contains("test:lower:parameter#text")
        }));

        document.design.parameters[0].definition = ParameterDefinition::Expression(
            Expression::Neutral(Neutral(Node::Reference(reference(&text.id)))),
        );
        document.design.parameters[0].value = None;
        assert_unavailable(
            &lower(&document).unwrap(),
            &document.design.parameters[0].id,
        );
    }

    #[test]
    fn base_scope_and_unique_names() {
        let mut ir = ir();
        let mut second = ir.design.parameters[0].clone();
        second.id = "test:lower:parameter#2".try_into().unwrap();
        ir.design.parameters.push(second);
        let lowered = lower(&ir).unwrap();
        assert_eq!(
            lowered
                .parameters
                .iter()
                .map(|p| p.name.as_str())
                .collect::<Vec<_>>(),
            ["w", "w_2"]
        );
        assert!(lowered.lineage.losses.borrow().iter().any(|note| {
            note.code.to_string() == "export/parameter.renamed"
                && note.severity == Severity::Info
                && note.message.contains("test:lower:parameter#2: w -> w_2")
        }));
        assert_eq!(lowered.features.len(), 1);
        assert!(!lowered.features[0].suppressed);
        assert_eq!(lowered.features[0].id, 1);
    }

    #[test]
    fn unnamed_and_illegal_names_are_reported_and_references_follow_ids() {
        let mut ir = ir();
        ir.design.parameters[0].name = NonBlankString::new("2 widths");
        let mut second = ir.design.parameters[0].clone();
        second.id = "test:lower:parameter#2".try_into().unwrap();
        second.name = None;
        second.definition = ParameterDefinition::Expression(Expression::Neutral(Neutral(
            Node::Reference(reference(&ir.design.parameters[0].id)),
        )));
        ir.design.parameters.push(second);
        let lowered = lower(&ir).unwrap();
        assert_eq!(lowered.parameters[0].name, "_2_widths");
        assert_eq!(lowered.parameters[1].name, "parameter");
        assert_eq!(lowered.parameters[1].expression, "_2_widths");
        assert!(lowered.lineage.losses.borrow().iter().any(|note| {
            note.code.to_string() == "export/parameter.renamed"
                && note.message.contains("2 widths -> _2_widths")
                && note.message.contains("<unnamed> -> parameter")
        }));
    }

    #[test]
    fn an_opaque_parameter_stops_at_its_first_usable_cache() {
        let mut ir = ir();
        let mut foreign = ir.design.parameters[0].clone();
        foreign.id = "test:lower:parameter#foreign".try_into().unwrap();
        foreign.name = NonBlankString::new("depth");
        foreign.definition = ParameterDefinition::Expression(opaque());
        foreign.value = None;
        ir.design.parameters.push(foreign.clone());
        let lowered = lower(&ir).unwrap();
        assert_unavailable(&lowered, &foreign.id);
        assert_eq!(lowered.parameters[0].name, "w");
        assert_eq!(lowered.features.len(), 1);

        let reader = &mut ir.design.parameters[0];
        reader.definition = ParameterDefinition::Expression(Expression::Neutral(Neutral(
            parse("2 * $0", &[reference(&foreign.id)], &[]).unwrap(),
        )));
        reader.value = Some(number(12.0));
        let lowered = lower(&ir).unwrap();
        assert_unavailable(&lowered, &foreign.id);
        assert_eq!(lowered.parameters[0].expression, "12 mm");
        ir.design.parameters[0].value = None;
        let lowered = lower(&ir).unwrap();
        assert!(lowered.parameters.is_empty());
        assert_unavailable(&lowered, &ir.design.parameters[0].id);

        ir.design.parameters[1].value = Some(number(6.0));
        let lowered = lower(&ir).unwrap();
        assert_eq!(lowered.parameters[0].expression, "2 * depth");
        assert_eq!(lowered.parameters[1].expression, "6 mm");
        assert!(lowered.lineage.losses.borrow().iter().any(|note| {
            note.code.to_string() == "export/parameter.flattened"
                && note.message.contains(foreign.id.as_str())
                && !note.message.contains(ir.design.parameters[0].id.as_str())
        }));
        assert!(super::super::parameter_text(&ir, &ir.design.parameters[1]).is_err());
    }

    #[test]
    fn only_the_measure_is_frozen_and_patch_cannot_hide_it() {
        let mut ir = ir();
        let mut measured = ir.design.parameters[0].clone();
        measured.id = "test:lower:parameter#measured".try_into().unwrap();
        measured.name = NonBlankString::new("measured");
        let measure = Measure {
            kind: MeasureKind::Length,
            of: MeasureTarget::Model,
            cached: FiniteReal::new(3.0),
        };
        measured.definition = ParameterDefinition::Expression(Expression::Neutral(Neutral(
            parse(
                "$0 + @0",
                &[reference(&ir.design.parameters[0].id)],
                &[measure],
            )
            .unwrap(),
        )));
        measured.value = None;
        ir.design.parameters.push(measured.clone());
        let lowered = lower(&ir).unwrap();
        assert_eq!(lowered.parameters[1].expression, "w + 3 mm");
        assert!(lowered.lineage.losses.borrow().iter().any(|loss| {
            loss.code.to_string() == "export/parameter.flattened"
                && loss.message.contains(measured.id.as_str())
        }));
        assert!(super::super::parameter_text(&ir, &measured).is_err());
    }

    #[test]
    fn base_arrangement_replaces_expression_cache_definition_and_suppression() {
        let mut ir = ir();
        let id: ArrangementId = "test:lower:arrangement#1".try_into().unwrap();
        let parameter = ir.design.parameters[0].id.clone();
        let mut overrides = Overrides::default();
        overrides.parameters.insert(
            parameter.clone(),
            ParameterOverride {
                expression: Some(opaque()),
                value: Some(number(7.0)),
            },
        );
        let mut definition = ir.design.features[0].definition.clone();
        definition.operation = FeatureOperation::Sketch("test:lower:sketch#1".try_into().unwrap());
        overrides.features.insert(
            ir.design.features[0].id.clone(),
            FeatureStateOverride {
                suppressed: Some(true),
                definition: Some(definition.clone()),
            },
        );
        ir.design.arrangements.push(Arrangement {
            id: id.clone(),
            scope: ir.design.scopes[0].definition.clone(),
            name: None,
            kind: None,
            configuration: None,
            overrides,
            appearances: Vec::new(),
            moves: Vec::new(),
            nested: Vec::new(),
            unstated: None,
            native_ref: None,
        });
        ir.design.scopes[0].active_arrangements.insert(id);
        let lowered = lower(&ir).unwrap();
        assert_eq!(lowered.parameters[0].expression, "7 mm");
        assert!(lowered.features[0].suppressed);
        assert_eq!(lowered.features[0].feature.definition, definition);

        ir.design.arrangements[0]
            .overrides
            .parameters
            .get_mut(&parameter)
            .unwrap()
            .value = None;
        assert_unavailable(&lower(&ir).unwrap(), &parameter);
        ir.design.arrangements[0].overrides.parameters.clear();
        ir.design.parameters[0].definition = ParameterDefinition::Driven;
        ir.design.parameters[0].value = Some(number(5.0));
        assert_unavailable(&lower(&ir).unwrap(), &parameter);
    }

    #[test]
    fn unknown_suppression_does_not_default_to_active() {
        let mut ir = ir();
        let flag = &mut ir.design.parameters[0];
        flag.definition = ParameterDefinition::Expression(opaque());
        flag.kind = Some(ValueKind::Boolean);
        flag.unit = None;
        flag.value = None;
        ir.design.features[0].suppressed = Some(Dimension::Parameter(flag.id.clone()));
        assert!(matches!(lower(&ir), Err(CodecError::NotImplemented(_))));
    }

    #[test]
    fn refuses_features_in_a_non_root_scope() {
        let mut ir = ir();
        let definition: ProductDefinitionId = "test:lower:product-definition#2".try_into().unwrap();
        let mut scope = ir.design.scopes[0].clone();
        scope.definition = definition;
        ir.design.scopes.push(scope);

        assert!(matches!(lower(&ir), Err(CodecError::NotImplemented(_))));
    }

    #[test]
    fn refuses_parameters_in_a_non_root_scope() {
        let mut ir = ir();
        let definition: ProductDefinitionId = "test:lower:product-definition#2".try_into().unwrap();
        let mut scope = ir.design.scopes[0].clone();
        scope.definition = definition.clone();
        scope.roots.clear();
        ir.design.scopes.push(scope);

        let mut parameter = ir.design.parameters[0].clone();
        parameter.id = "test:lower:parameter#2".try_into().unwrap();
        parameter.scope = definition;
        ir.design.parameters.push(parameter);

        assert!(matches!(lower(&ir), Err(CodecError::NotImplemented(_))));
    }

    #[test]
    fn configuration_overrides_parameter_and_feature() {
        let mut ir = ir();
        let scope = ir.design.scopes[0].definition.clone();
        let id: ConfigurationId = "test:lower:configuration#1".try_into().unwrap();
        let mut overrides = Overrides::default();
        overrides.parameters.insert(
            ir.design.parameters[0].id.clone(),
            ParameterOverride {
                expression: Some(expression("30 mm")),
                value: None,
            },
        );
        overrides.features.insert(
            ir.design.features[0].id.clone(),
            FeatureStateOverride {
                suppressed: Some(true),
                definition: None,
            },
        );
        ir.design.configurations.push(DesignConfiguration {
            id: id.clone(),
            scope,
            name: None,
            position: None,
            parent: None,
            comment: None,
            overrides,
            active_arrangements: BTreeSet::new(),
            materials: Vec::new(),
            unstated: None,
            native_ref: None,
        });
        ir.design.scopes[0].active_configuration = Some(id);
        let lowered = lower(&ir).unwrap();
        assert_eq!(lowered.parameters[0].expression, "30 mm");
        assert!(lowered.features[0].suppressed);
    }

    #[test]
    fn unordered_group_accepts_sketches_but_refuses_solid_features() {
        let mut ir = ir();
        let root = ir.design.scopes[0].roots[0].clone();
        let feature = ir.design.features[0].id.clone();
        ir.design.containers[0] = Container::Unordered {
            id: root,
            name: None,
            kind: UnorderedKind::Group,
            members: [Member::Feature(feature.clone())].into_iter().collect(),
        };
        assert!(lower(&ir).is_err());
        ir.design.features[0].definition.operation =
            FeatureOperation::Sketch("test:lower:sketch#1".try_into().unwrap());
        let lowered = lower(&ir).unwrap();
        assert_eq!(lowered.features[0].feature.id, feature);
        ir.design.features[0].definition.operation =
            FeatureOperation::Spreadsheet("test:lower:spreadsheet#1".try_into().unwrap());
        assert_eq!(lower(&ir).unwrap().features[0].feature.id, feature);
    }

    #[test]
    fn unordered_group_accepts_joint_features() {
        let document = cadmpeg_core::json!({
            "format": "solidcraft/87", "name": "Assembly", "units": "mm",
            "params": [], "features": [],
            "components": [{"id": 1, "name": "Part", "parent": 0}],
            "occurrences": [
                {"id": 1, "component": 1, "parent": 0},
                {"id": 2, "component": 1, "parent": 0}
            ],
            "assembly": {"joints": [{
                "id": 1, "name": "Joint", "kind": "rigid",
                "a": {"occurrence": 1, "snap": {"type": "frame", "origin": [0, 0, 0], "x": [1, 0, 0], "z": [0, 0, 1]}},
                "b": {"occurrence": 2, "snap": {"type": "frame", "origin": [0, 0, 0], "x": [1, 0, 0], "z": [0, 0, 1]}}
            }]}
        });
        let options = DecodeOptions {
            demand: DecodeDepth::Design.into(),
            ..DecodeOptions::default()
        };
        let decoded = crate::SolidcraftCodec
            .decode(
                &mut Cursor::new(serde_json::to_vec(&document).unwrap()),
                &options,
            )
            .unwrap();
        let ir = EditableDecodeResult::from(decoded).ir().clone();
        let lowered = lower(&ir).unwrap();
        assert!(lowered.features.iter().any(|feature| matches!(
            feature.feature.definition.operation,
            FeatureOperation::Joint(_)
        )));
    }

    #[test]
    fn nested_container_rollback() {
        let mut ir = ir();
        let original = ir.design.features[0].id.clone();
        let mut second = ir.design.features[0].clone();
        second.id = "test:lower:feature#2".try_into().unwrap();
        ir.design.features.push(second.clone());
        let nested: ContainerId = "test:lower:container#2".try_into().unwrap();
        ir.design.containers.push(Container::Ordered {
            id: nested.clone(),
            name: None,
            kind: cadmpeg_ir::design::container::OrderedKind::Body,
            members: vec![Member::Feature(second.id.clone())],
            folders: Vec::new(),
            rollback: None,
            placement: None,
        });
        let root = ir.design.scopes[0].roots[0].clone();
        let Container::Ordered {
            members, rollback, ..
        } = ir
            .design
            .containers
            .iter_mut()
            .find(|c| c.id() == &root)
            .unwrap()
        else {
            panic!()
        };
        *members = vec![Member::Feature(original), Member::Container(nested.clone())];
        *rollback = Some(Rollback::Before(Member::Container(nested)));
        let lowered = lower(&ir).unwrap();
        assert_eq!(
            lowered
                .features
                .iter()
                .map(|f| f.rolled_back)
                .collect::<Vec<_>>(),
            [false, true]
        );
    }

    #[test]
    fn state_admission_requires_complete_current_chain() {
        let mut ir = ir();
        let scope = ir.design.scopes[0].definition.clone();
        let position = Position::Start(ir.design.scopes[0].roots[0].clone());
        let id: EvaluationId = "test:lower:evaluation#1".try_into().unwrap();
        ir.design.evaluations.push(Evaluation {
            id,
            scope: scope.clone(),
            configuration: None,
            of: Evaluated::State(position.clone()),
            status: EvaluationStatus::Current,
            content: Some(StateContent {
                base: StateBase::Empty,
                delta: StateDelta::default(),
            }),
            native_ref: None,
        });
        let limits = ResourceLimits::default();
        assert!(admit_state(&ir, &scope, None, &position, &limits).is_some());
        let limited = ResourceLimits {
            max_state_chain_depth: 0,
            ..limits
        };
        assert!(admit_state(&ir, &scope, None, &position, &limited).is_none());
        let other: ConfigurationId = "test:lower:configuration#other".try_into().unwrap();
        assert!(admit_state(&ir, &scope, Some(&other), &position, &limits).is_none());
        for status in [EvaluationStatus::Stale, EvaluationStatus::Failed] {
            ir.design.evaluations[0].status = status;
            assert!(admit_state(&ir, &scope, None, &position, &limits).is_none());
        }
        ir.design.evaluations[0].status = EvaluationStatus::Current;
        ir.design.evaluations[0].content.as_mut().unwrap().base =
            StateBase::Evaluation("test:lower:evaluation#missing".try_into().unwrap());
        assert!(admit_state(&ir, &scope, None, &position, &limits).is_none());
    }
}
