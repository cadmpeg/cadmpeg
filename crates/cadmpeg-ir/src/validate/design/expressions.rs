// SPDX-License-Identifier: Apache-2.0
//! Expressions and parameter references (§5.12, §5.13): every expression the
//! design root states, a program's statements, a sheet-metal rule's bend
//! allowances, and a process parameter's references.
//!
//! A `Neutral` tree reads only after its canonical text parses and prints
//! back to itself, and a design expression's references are design
//! references by type, so those two rules hold by construction.

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;

use super::parameters::{node_references, references};
use super::records::DesignRecords;
use super::records::MemberKey;
use super::selections::check_path;
use super::walk::{Collect, ExpressionPlace, Walk};
use crate::design::configuration::ParameterOverride;
use crate::design::dimension::{ParamRef, ParameterRef, RefTarget};
use crate::design::edit::{check_types, kind_type, ExpressionSite, Type};
use crate::design::expr::{Expression, ExpressionToken, Measure, MeasureKind, MeasureTarget, Node};
use crate::design::feature::Feature;
use crate::design::ids::ParameterId;
use crate::design::parameter::{ParameterDefinition, ParameterOwner};
use crate::design::program::{ProgramBody, Statement};
use crate::design::selection::{Anchor, Picks, StepRef};
use crate::design::units::ValueKind;
use crate::process::groups::ProcessDefinition;
use crate::products::Storage;
use crate::report::check::Finding;
use crate::validate::cycles::cycles;

/// Where one expression occurs.
#[derive(Clone, Copy)]
pub(super) struct Site<'a> {
    /// The record that holds the expression.
    pub(super) entity: &'a str,
    /// The kind the root has, where the site states one.
    pub(super) kind: Option<&'a ValueKind>,
    /// Whether the expression is a feature-owned parameter's, whose measures
    /// may be anchored `Input`.
    pub(super) feature_owned: bool,
    /// The variables in scope.
    pub(super) variables: ExpressionSite,
    /// The definition whose design holds the expression, from which a
    /// `through` path resolves; `None` where the holder states none.
    pub(super) scope: Option<&'a str>,
    /// Whether the expression states a design parameter's value: its
    /// definition, or a configuration's, an arrangement's, or an
    /// occurrence's override of it.
    pub(super) parameter_value: bool,
}

pub(super) fn check_expressions(
    ctx: &DecodeContext<'_>,
    index: &DesignRecords<'_>,
    findings: &mut Vec<Finding>,
) -> Result<(), CodecError> {
    let design = &index.ir.design;
    for parameter in &design.parameters {
        if let ParameterDefinition::Expression(expression) = &parameter.definition {
            let site = Site {
                entity: parameter.id.as_str(),
                kind: parameter.kind.as_ref(),
                feature_owned: matches!(parameter.owner, Some(ParameterOwner::Feature(_))),
                variables: ExpressionSite::Parameter,
                scope: Some(parameter.scope.as_str()),
                parameter_value: true,
            };
            check_kindless(site, expression, findings);
            check_expression(index, site, expression, findings);
        }
    }
    for configuration in &design.configurations {
        check_overrides(
            index,
            configuration.id.as_str(),
            &configuration.overrides.parameters,
            findings,
        );
    }
    for arrangement in &design.arrangements {
        check_overrides(
            index,
            arrangement.id.as_str(),
            &arrangement.overrides.parameters,
            findings,
        );
    }
    for scope in &design.scopes {
        for occurrence in scope.occurrences.values() {
            check_overrides(
                index,
                scope.definition.as_str(),
                &occurrence.parameters,
                findings,
            );
        }
    }
    for program in &design.programs {
        let site = Site {
            entity: program.id.as_str(),
            kind: None,
            feature_owned: false,
            variables: ExpressionSite::Parameter,
            scope: Some(program.scope.as_str()),
            parameter_value: false,
        };
        match &program.body {
            ProgramBody::Neutral(statements) => check_statements(index, site, statements, findings),
            ProgramBody::Source { tokens, .. } => {
                check_tokens(site.entity, tokens, findings);
                for token in tokens {
                    if let ExpressionToken::Reference(reference) = token {
                        check_reference(index, site, reference, findings);
                    }
                }
            }
        }
    }
    for rule in &design.sheet_metal_rules {
        let site = Site {
            entity: rule.id.as_str(),
            kind: None,
            feature_owned: false,
            variables: ExpressionSite::BendAllowance,
            scope: None,
            parameter_value: false,
        };
        let mut walked = Collect::new(ctx);
        rule.walk(&mut walked)?;
        for (place, expression) in walked.expressions {
            let expected = place_kind(place);
            let site = Site {
                kind: expected.as_ref(),
                ..site
            };
            check_expression(index, site, expression, findings);
        }
    }
    for feature in &design.features {
        check_feature_expressions(ctx, index, feature, findings)?;
    }
    check_process_parameters(index, findings);
    check_external_kinds(index, findings);
    check_cycles(index, findings);
    Ok(())
}

fn check_overrides(
    index: &DesignRecords<'_>,
    entity: &str,
    overrides: &BTreeMap<ParameterId, ParameterOverride>,
    findings: &mut Vec<Finding>,
) {
    for (parameter, stated) in overrides {
        let (Some(expression), Some(record)) =
            (&stated.expression, index.parameters.get(parameter.as_str()))
        else {
            continue;
        };
        let site = Site {
            entity,
            kind: record.kind.as_ref(),
            feature_owned: matches!(record.owner, Some(ParameterOwner::Feature(_))),
            variables: ExpressionSite::Parameter,
            scope: Some(record.scope.as_str()),
            parameter_value: true,
        };
        check_kindless(site, expression, findings);
        check_expression(index, site, expression, findings);
    }
}

/// The expression of a design parameter's value that states no kind is
/// `Source` (§5.12).
fn check_kindless(site: Site<'_>, expression: &Expression, findings: &mut Vec<Finding>) {
    if site.kind.is_none() && matches!(expression, Expression::Neutral(_)) {
        super::error(
            findings,
            site.entity,
            crate::rule!(
                "design.parameter-no-kind-expression-source",
                "parameter has no kind, so its expression is `source`"
            ),
        );
    }
}

/// Every rule of part 10 on one expression: its references, its tokens, its
/// type, and its measures.
pub(super) fn check_expression(
    index: &DesignRecords<'_>,
    site: Site<'_>,
    expression: &Expression,
    findings: &mut Vec<Finding>,
) {
    for reference in references(expression) {
        check_reference(index, site, reference, findings);
    }
    if let Expression::Neutral(neutral) = expression {
        check_external_place(site, &neutral.0, findings);
    }
    match expression {
        Expression::Neutral(neutral) => check_tree(index, site, &neutral.0, findings),
        Expression::Source {
            dialect: _,
            tokens,
            unplaced,
        } => {
            check_tokens(site.entity, tokens, findings);
            check_unplaced(site.entity, tokens, unplaced, findings);
        }
    }
}

/// An `External` reference of a `Neutral` tree is the whole tree of an
/// expression that states a design parameter's value (§5.13).
fn check_external_place(site: Site<'_>, root: &Node<ParameterRef>, findings: &mut Vec<Finding>) {
    let external =
        |reference: &ParameterRef| matches!(reference.target, RefTarget::External { .. });
    let whole = matches!(root, Node::Reference(reference) if external(reference));
    let placed = node_references(root).into_iter().any(external);
    if placed && !(whole && site.parameter_value) {
        super::error(
            findings,
            site.entity,
            crate::rule!("design.external-reference-not-whole-tree-expression", "an External reference is not the whole tree of an expression that states a design parameter's value"),
        );
    }
}

/// `Source` tokens hold at least one `Text` token. An empty token list, a
/// parameter whose value and text the decoder did not read, is left
/// unchecked (interim, gap 20261119-X3-1).
fn check_tokens<R>(entity: &str, tokens: &[ExpressionToken<R>], findings: &mut Vec<Finding>) {
    if !tokens.is_empty()
        && !tokens
            .iter()
            .any(|token| matches!(token, ExpressionToken::Text(_)))
    {
        super::error(
            findings,
            entity,
            crate::rule!(
                "design.source-expression-holds-no-text-token",
                "source expression holds no text token"
            ),
        );
    }
}

/// A reference whose place in the text is not read is stated once, and not
/// beside a token that places it.
fn check_unplaced<R: PartialEq>(
    entity: &str,
    tokens: &[ExpressionToken<R>],
    unplaced: &[R],
    findings: &mut Vec<Finding>,
) {
    let repeated = unplaced.iter().enumerate().any(|(index, reference)| {
        unplaced[..index].contains(reference)
            || tokens
                .iter()
                .filter_map(ExpressionToken::reference)
                .any(|placed| placed == reference)
    });
    if repeated {
        super::error(
            findings,
            entity,
            crate::rule!(
                "design.source-expression-repeats-unplaced-reference",
                "source expression states an unplaced reference twice, or beside its token"
            ),
        );
    }
}

/// The type of a design parameter reference: its parameter's kind, unknown
/// where the parameter is not in the document.
fn design_type(index: &DesignRecords<'_>, reference: &ParameterRef) -> Result<Type, String> {
    match &reference.target {
        RefTarget::Parameter(target) => match index.parameters.get(target.as_str()) {
            Some(record) => {
                let kind = record.kind.as_ref();
                let kind = kind.ok_or_else(|| format!("{} states no kind", target.as_str()))?;
                Type::of_kind(kind).ok_or_else(|| {
                    format!(
                        "{} has the kind {kind:?}, with no neutral value",
                        target.as_str()
                    )
                })
            }
            None => Ok(Type::Unknown),
        },
        RefTarget::External { .. } => Ok(Type::Unknown),
    }
}

/// A design neutral tree type-checks, its root has the site's kind, and its
/// measures are anchored and sized as their kinds take.
fn check_tree(
    index: &DesignRecords<'_>,
    site: Site<'_>,
    root: &Node<ParameterRef>,
    findings: &mut Vec<Finding>,
) {
    check_typed_tree(
        site,
        root,
        &|reference| design_type(index, reference),
        findings,
    );
}

/// A neutral tree type-checks with `type_of` giving each reference's type,
/// its root has the site's kind (a number for a law), and its measures are
/// anchored and sized as their kinds take.
fn check_typed_tree<R>(
    site: Site<'_>,
    root: &Node<R>,
    type_of: &dyn Fn(&R) -> Result<Type, String>,
    findings: &mut Vec<Finding>,
) {
    match check_types(root, site.variables, type_of) {
        Err(reason) => super::error(
            findings,
            site.entity,
            crate::rule!(
                "design.expression-does-not-type-check",
                "expression does not type-check: {reason}"
            ),
        ),
        Ok(found) => {
            let root_kind = match (site.kind, site.variables) {
                (_, ExpressionSite::Law) if matches!(found, Type::Boolean | Type::Text) => {
                    Err((false, format!("a law's value is a number, not {found:?}")))
                }
                (Some(kind), ExpressionSite::Law | ExpressionSite::BendAllowance) => {
                    kind_type(kind, found).map_err(|reason| (true, reason))
                }
                (Some(kind), ExpressionSite::Parameter) => {
                    kind_type(kind, found).map_err(|reason| (false, reason))
                }
                (None, _) => Ok(()),
            };
            match root_kind {
                Ok(()) => {}
                Err((true, reason)) => {
                    super::error(
                        findings,
                        site.entity,
                        crate::rule!(
                            "design.expression-root-does-not-place-quantity",
                            "expression's root does not have the quantity its place takes: {reason}"
                        ),
                    );
                }
                Err((false, reason)) => super::error(
                    findings,
                    site.entity,
                    crate::rule!(
                        "design.expression-root-does-not-parameter-kind",
                        "expression's root does not have the parameter's kind: {reason}"
                    ),
                ),
            }
        }
    }
    for measure in measures(root) {
        check_measure(site, measure, findings);
    }
}

/// The measures of a neutral tree, walked without recursion.
pub(super) fn measures<R>(root: &Node<R>) -> Vec<&Measure> {
    let mut found = Vec::new();
    let mut pending = vec![root];
    while let Some(node) = pending.pop() {
        match node {
            Node::Measure(measure) => found.push(&**measure),
            Node::Unary { .. }
            | Node::Binary { .. }
            | Node::Sum { .. }
            | Node::Product { .. }
            | Node::All(_)
            | Node::Any(_)
            | Node::Call { .. }
            | Node::If { .. } => pending.extend(node.operands()),
            Node::Number { .. }
            | Node::Constant(_)
            | Node::Boolean(_)
            | Node::Text(_)
            | Node::Reference(_)
            | Node::LawParameter
            | Node::Bend(_) => {}
        }
    }
    found
}

/// A measure's selection is anchored `Pinned`, `Current`, or, in a
/// feature-owned parameter's expression, `Input`; `Distance` and `Angle`
/// select two picks, the others one or more.
fn check_measure(site: Site<'_>, measure: &Measure, findings: &mut Vec<Finding>) {
    let entity = site.entity;
    let two = matches!(measure.kind, MeasureKind::Distance | MeasureKind::Angle);
    let selection = match &measure.of {
        MeasureTarget::Selection(selection) => selection,
        MeasureTarget::Model => {
            if two {
                super::error(
                    findings,
                    entity,
                    crate::rule!(
                        "design.measure-reads-whole-model-selects-two",
                        "a {:?} measure reads the whole model; it selects two picks",
                        measure.kind
                    ),
                );
            }
            return;
        }
    };
    match &selection.at {
        Anchor::Pinned(_) | Anchor::Current => {}
        Anchor::Input if site.feature_owned => {}
        Anchor::Input => super::error(
            findings,
            entity,
            crate::rule!(
                "design.measure-anchored-input-outside-feature-owned",
                "a measure is anchored `input` outside a feature-owned parameter's expression"
            ),
        ),
        Anchor::Native(_) => super::error(
            findings,
            entity,
            crate::rule!(
                "design.measure-selection-anchored-native",
                "a measure's selection is anchored `native`"
            ),
        ),
    }
    let count = match &selection.picks {
        Picks::Named(picks) => picks.as_slice().len(),
        Picks::Unread | Picks::Rule { .. } => return,
    };
    if two && count != 2 {
        super::error(
            findings,
            entity,
            crate::rule!(
                "design.measure-selects-picks-selects-two",
                "a {:?} measure selects {count} picks; it selects two",
                measure.kind
            ),
        );
    } else if count == 0 {
        super::error(
            findings,
            entity,
            crate::rule!(
                "design.measure-selects-no-pick",
                "a {:?} measure selects no pick",
                measure.kind
            ),
        );
    }
}

/// A program's statements: each `Assign` value has its target's kind, and
/// each condition is Boolean.
fn check_statements(
    index: &DesignRecords<'_>,
    site: Site<'_>,
    statements: &[Statement],
    findings: &mut Vec<Finding>,
) {
    let mut pending: Vec<&Statement> = statements.iter().rev().collect();
    while let Some(statement) = pending.pop() {
        match statement {
            Statement::Assign { target, value } => {
                check_reference(index, site, target, findings);
                let kind = match &target.target {
                    RefTarget::Parameter(parameter) => index
                        .parameters
                        .get(parameter.as_str())
                        .and_then(|record| record.kind.as_ref()),
                    RefTarget::External { .. } => None,
                };
                let site = Site { kind, ..site };
                check_neutral(index, site, &value.0, findings);
            }
            Statement::If {
                condition,
                then,
                otherwise,
            } => {
                let site = Site {
                    kind: Some(&ValueKind::Boolean),
                    ..site
                };
                check_neutral(index, site, &condition.0, findings);
                pending.extend(otherwise.iter().rev());
                pending.extend(then.iter().rev());
            }
        }
    }
}

fn check_neutral(
    index: &DesignRecords<'_>,
    site: Site<'_>,
    root: &Node<ParameterRef>,
    findings: &mut Vec<Finding>,
) {
    for reference in node_references(root) {
        check_reference(index, site, reference, findings);
    }
    check_tree(index, site, root, findings);
}

/// A reference resolves: a `Parameter` exists, an `External` definition
/// exists, and a `through` path names occurrences of the model and ends at a
/// prototype that is the target's scope.
pub(super) fn check_reference(
    index: &DesignRecords<'_>,
    site: Site<'_>,
    reference: &ParameterRef,
    findings: &mut Vec<Finding>,
) {
    let entity = site.entity;
    let target_scope = match &reference.target {
        RefTarget::Parameter(target) => match index.parameters.get(target.as_str()) {
            Some(record) => Some(record.scope.as_str()),
            None => {
                super::error(
                    findings,
                    entity,
                    crate::rule!(
                        "design.expression-references-no-parameter-design",
                        "expression references {}, which is no parameter of the design",
                        target.as_str()
                    ),
                );
                None
            }
        },
        RefTarget::External { definition, .. } => {
            let definition = definition.as_str();
            match index.definitions.get(definition).map(|record| &record.storage) {
                None => super::error(
                    findings,
                    entity,
                    crate::rule!("design.expression-references-parameter-no-product-definition", "expression references a parameter of {definition}, which is no product definition"),
                ),
                Some(Storage::External(_)) => {}
                Some(Storage::Embedded | Storage::File { .. }) => super::error(
                    findings,
                    entity,
                    crate::rule!("design.expression-references-parameter-name-no-external", "expression references a parameter of {definition} by name, but {definition} is no external definition"),
                ),
            }
            Some(definition)
        }
    };
    let Some(path) = &reference.through else {
        return;
    };
    let moved = index.moved_occurrences();
    check_path(index, site.scope, path, moved, entity, findings);
    let last = match path.0.last().map(|step| &step.occurrence) {
        Some(StepRef::Occurrence(occurrence)) => index.prototype(occurrence.as_str()),
        Some(StepRef::Native(_)) | None => None,
    };
    if let (Some(last), Some(target_scope)) = (last, target_scope) {
        if last != target_scope {
            super::error(
                findings,
                entity,
                crate::rule!("design.parameter-reference-through-path-ends-not", 
                    "a parameter reference's `through` path ends at {last}, not at the target's scope {target_scope}"
                ),
            );
        }
    }
}

/// Every expression a feature's operation holds: its laws, its bend
/// allowances, and its pattern instances' seed expressions.
fn check_feature_expressions(
    ctx: &DecodeContext<'_>,
    index: &DesignRecords<'_>,
    feature: &Feature,
    findings: &mut Vec<Finding>,
) -> Result<(), CodecError> {
    let mut walked = Collect::new(ctx);
    feature.definition.operation.walk(&mut walked)?;
    let entity = feature.id.as_str();
    for (place, expression) in walked.expressions {
        let expected = place_kind(place);
        let base = Site {
            entity,
            kind: None,
            feature_owned: false,
            variables: ExpressionSite::Parameter,
            scope: index.scope_of(MemberKey::Feature(entity)),
            parameter_value: false,
        };
        let site = match place {
            ExpressionPlace::Law(_) => Site {
                kind: expected.as_ref(),
                variables: ExpressionSite::Law,
                ..base
            },
            ExpressionPlace::BendAllowance(_) => Site {
                kind: expected.as_ref(),
                variables: ExpressionSite::BendAllowance,
                ..base
            },
            ExpressionPlace::Seed(parameter) => {
                let record = index.parameters.get(parameter);
                Site {
                    kind: record.and_then(|record| record.kind.as_ref()),
                    feature_owned: record.is_some_and(|record| {
                        matches!(record.owner, Some(ParameterOwner::Feature(_)))
                    }),
                    ..base
                }
            }
        };
        check_expression(index, site, expression, findings);
    }
    Ok(())
}

/// The kind of the value an expression's place takes: a law's quantity, and
/// the quantity a bend equation's `yields` states (part 10).
fn place_kind(place: ExpressionPlace<'_>) -> Option<ValueKind> {
    match place {
        ExpressionPlace::Law(quantity) | ExpressionPlace::BendAllowance(quantity) => {
            quantity.map(ValueKind::Quantity)
        }
        ExpressionPlace::Seed(_) => None,
    }
}

/// A process parameter with no kind holds a `Number` and has a `Source`
/// expression, no neutral tree references it, a stated value follows a stated
/// kind, each reference of its expression resolves, and a neutral expression
/// type-checks with a root of the stated kind.
pub(super) fn check_process_parameters(index: &DesignRecords<'_>, findings: &mut Vec<Finding>) {
    let process = &index.ir.process;
    let kinds: BTreeMap<&str, Option<&ValueKind>> = process
        .parameters
        .iter()
        .map(|parameter| (parameter.id.as_str(), parameter.kind.as_ref()))
        .collect();
    let type_of = |reference: &ParamRef| match reference {
        ParamRef::Process(target) => match kinds.get(target.as_str()) {
            Some(Some(kind)) => Type::of_kind(kind).ok_or_else(|| {
                format!(
                    "{} has the kind {kind:?}, with no neutral value",
                    target.as_str()
                )
            }),
            Some(None) | None => Ok(Type::Unknown),
        },
        ParamRef::Design(design) => design_type(index, design),
    };
    for parameter in &process.parameters {
        let entity = parameter.id.as_str();
        if let Some(value) = &parameter.value {
            if !super::parameter_records::follows_kind(parameter.kind.as_ref(), value) {
                super::error(
                    findings,
                    entity,
                    crate::rule!(
                        "design.process-parameter-value-does-not-follow",
                        "process parameter's value {value:?} does not follow its kind {:?}",
                        parameter.kind
                    ),
                );
            }
        }
        let ProcessDefinition::Expression(expression) = &parameter.definition else {
            continue;
        };
        let refs: Vec<&ParamRef> = match expression {
            Expression::Neutral(neutral) => {
                if parameter.kind.is_none() {
                    super::error(
                        findings,
                        entity,
                        crate::rule!(
                            "design.process-parameter-no-kind-expression-source",
                            "process parameter has no kind, so its expression is `source`"
                        ),
                    );
                }
                for reference in node_references(&neutral.0) {
                    if let ParamRef::Design(ParameterRef {
                        target: RefTarget::External { .. },
                        ..
                    }) = reference
                    {
                        super::error(
                            findings,
                            entity,
                            crate::rule!(
                                "design.process-expression-holds-external-reference",
                                "a process expression holds an External reference"
                            ),
                        );
                    }
                    if let ParamRef::Process(target) = reference {
                        if let Some(None) = kinds.get(target.as_str()) {
                            super::error(
                                findings,
                                entity,
                                crate::rule!("design.neutral-expression-references-process-parameter-no",
                                    "neutral expression references {}, a process parameter with no kind",
                                    target.as_str()
                                ),
                            );
                        }
                    }
                }
                let site = Site {
                    entity,
                    kind: parameter.kind.as_ref(),
                    feature_owned: false,
                    variables: ExpressionSite::Parameter,
                    scope: None,
                    parameter_value: false,
                };
                check_typed_tree(site, &neutral.0, &type_of, findings);
                node_references(&neutral.0)
            }
            Expression::Source { tokens, .. } => {
                check_tokens(entity, tokens, findings);
                tokens
                    .iter()
                    .filter_map(|token| match token {
                        ExpressionToken::Reference(reference) => Some(reference),
                        ExpressionToken::Text(_) => None,
                    })
                    .collect()
            }
        };
        for reference in refs {
            match reference {
                ParamRef::Process(target) if !kinds.contains_key(target.as_str()) => super::error(
                    findings,
                    entity,
                    crate::rule!(
                        "design.expression-references-no-process-parameter",
                        "expression references {}, which is no process parameter",
                        target.as_str()
                    ),
                ),
                ParamRef::Process(_) => {}
                ParamRef::Design(design) => {
                    let site = Site {
                        entity,
                        kind: None,
                        feature_owned: false,
                        variables: ExpressionSite::Parameter,
                        scope: None,
                        parameter_value: false,
                    };
                    check_reference(index, site, design, findings);
                }
            }
        }
    }
}

/// The parameters of one scope whose expressions are the `External`
/// reference to one definition, by one name, through one path, have one
/// kind (§5.13). A `Native` kind and an absent one state none to compare.
fn check_external_kinds(index: &DesignRecords<'_>, findings: &mut Vec<Finding>) {
    let mut first = BTreeMap::new();
    for parameter in &index.ir.design.parameters {
        let ParameterDefinition::Expression(Expression::Neutral(neutral)) = &parameter.definition
        else {
            continue;
        };
        let Node::Reference(ParameterRef {
            target: RefTarget::External { definition, name },
            through,
        }) = &neutral.0
        else {
            continue;
        };
        if matches!(parameter.kind, Some(ValueKind::Native(_)) | None) {
            continue;
        }
        let key = (
            parameter.scope.as_str(),
            definition.as_str(),
            name.as_str(),
            through.as_ref(),
        );
        let earlier = *first.entry(key).or_insert(parameter);
        if earlier.kind != parameter.kind {
            super::error(
                findings,
                parameter.id.as_str(),
                crate::rule!(
                    "design.external-reference-parameters-one-kind",
                    "parameter is the External reference {} of {} as {} is, with another kind",
                    name.as_str(),
                    definition.as_str(),
                    earlier.id.as_str()
                ),
            );
        }
    }
}

/// Parameter reference cycles through the parameters' own expressions are
/// Warnings (D6).
fn check_cycles(index: &DesignRecords<'_>, findings: &mut Vec<Finding>) {
    let mut graph: BTreeMap<&str, BTreeSet<&str>> = BTreeMap::new();
    for (&id, parameter) in &index.parameters {
        let targets = graph.entry(id).or_default();
        if let ParameterDefinition::Expression(expression) = &parameter.definition {
            for reference in references(expression) {
                if let RefTarget::Parameter(target) = &reference.target {
                    if let Some((&target, _)) = index.parameters.get_key_value(target.as_str()) {
                        targets.insert(target);
                    }
                }
            }
        }
    }
    for cycle in cycles(&graph) {
        super::warning(
            findings,
            cycle[0],
            crate::rule!(
                "design.parameters-reference-other-cycle",
                "parameters {} reference each other in a cycle",
                cycle.join(", ")
            ),
        );
    }
}
