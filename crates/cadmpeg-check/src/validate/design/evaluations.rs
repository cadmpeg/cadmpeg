// SPDX-License-Identifier: Apache-2.0
//! Positions, evaluations, and current geometry (§5.3, §5.4, §5.5, §5.10).

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_core::CodecError;

use super::parameters;
use super::selections::check_path;
use cadmpeg_ir::design::container::Container;
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::evaluation::{EvaluationStatus, StateBase};
use cadmpeg_ir::design::feature::{builds_tool_body, Feature, FeatureOperation, NativeGeometry};
use cadmpeg_ir::design::ids::ConfigurationId;
use cadmpeg_ir::design::refs::Position;
use cadmpeg_ir::design::selection::OccurrencePath;
use cadmpeg_ir::design::state_chain::ArenaChains;
use cadmpeg_ir::products::ProductDefinition;
use cadmpeg_ir::queries::design::{DesignRecords, MemberKey, OfKey, PositionKey};
use cadmpeg_ir::report::check::Finding;
use cadmpeg_ir::tessellation::Meshed;

/// A position names an existing member of a container, an ordered container
/// that is a root of its scope, or the start of an existing ordered
/// container (§5.3). Returns whether it does.
pub(in crate::validate) fn check_position(
    index: &DesignRecords<'_>,
    position: PositionKey<'_>,
    entity: &str,
    findings: &mut Vec<Finding>,
) -> bool {
    match position {
        PositionKey::Start(id) => {
            let ordered = matches!(index.containers.get(id), Some(Container::Ordered { .. }));
            if !ordered {
                super::error(
                    findings,
                    entity,
                    cadmpeg_ir::rule!(
                        "design.names-no-ordered-container-design",
                        "{position} names no ordered container of the design"
                    ),
                );
            }
            ordered
        }
        PositionKey::After(MemberKey::Container(id))
            if matches!(index.containers.get(id), Some(Container::Unordered { .. })) =>
        {
            super::error(
                findings,
                entity,
                cadmpeg_ir::rule!("design.position-after-unordered-container",
                    "{position} names unordered container {id}, whose members have their own results; it names no state"
                ),
            );
            false
        }
        PositionKey::After(member) => {
            let ordered_root = matches!(
                member,
                MemberKey::Container(id)
                    if index.roots.contains_key(id)
                        && matches!(index.containers.get(id), Some(Container::Ordered { .. }))
            );
            let listed = ordered_root
                || (index.member_exists(member)
                    && (index.parents.contains_key(&member) || index.members_unstated()));
            if !listed {
                super::error(
                    findings,
                    entity,
                    cadmpeg_ir::rule!(
                        "design.names-no-member-container-no-ordered",
                        "{position} names no member of a container and no ordered root container"
                    ),
                );
            }
            listed
        }
    }
}

/// The feature `position` is after, where it is a feature member of an
/// unordered container: `After(m)` is then `m`'s own result (§5.3).
fn unordered_feature<'a>(
    index: &DesignRecords<'a>,
    position: PositionKey<'_>,
) -> Option<&'a Feature> {
    let PositionKey::After(MemberKey::Feature(id)) = position else {
        return None;
    };
    match index.container_of(position) {
        Some(Container::Unordered { .. }) => index.features.get(id).copied(),
        _ => None,
    }
}

/// Whether a feature member of an unordered container has a result of its
/// own in `configuration` (§5.3): it has none where it is stateless there or
/// its operation there places or connects occurrences. `None` where that
/// operation is `Native` and its geometry fact does not decide it.
fn has_own_result(
    index: &DesignRecords<'_>,
    feature: &Feature,
    configuration: Option<&str>,
) -> Option<bool> {
    let operation = &index.definition_in(feature, configuration, None)?.operation;
    if let FeatureOperation::Native { geometry, .. } = operation {
        return (*geometry == Some(NativeGeometry::None)).then_some(false);
    }
    if is_stateless(index, feature, configuration)? {
        return Some(false);
    }
    Some(!operation.places_occurrences())
}

/// A `Pinned` anchor or a `StateBase::Current` is at no `After(m)` for a
/// feature `m` of an unordered container that has no result of its own in
/// any configuration of its scope (§5.3). Returns whether it is not.
pub(in crate::validate) fn check_resulting_position(
    index: &DesignRecords<'_>,
    position: PositionKey<'_>,
    entity: &str,
    findings: &mut Vec<Finding>,
) -> bool {
    let Some(feature) = unordered_feature(index, position) else {
        return true;
    };
    let id = feature.id.as_str();
    let configurations: Vec<Option<&str>> = match index
        .scope_of(MemberKey::Feature(id))
        .and_then(|scope| index.scope_configurations.get(scope))
    {
        Some(configurations) => configurations
            .iter()
            .map(|configuration| Some(configuration.id.as_str()))
            .collect(),
        None => vec![None],
    };
    let resultless = configurations
        .into_iter()
        .all(|configuration| has_own_result(index, feature, configuration) == Some(false));
    if resultless {
        super::error(
            findings,
            entity,
            cadmpeg_ir::rule!("design.position-after-member-without-result",
                "{position} is after {id}, a member of an unordered container with no result of its own in any configuration of its scope; it names no state"
            ),
        );
    }
    !resultless
}

fn current_positions<'a>(index: &DesignRecords<'a>, scope: &str) -> BTreeSet<PositionKey<'a>> {
    index
        .scopes
        .get(scope)
        .map(|scope| {
            scope
                .current
                .iter()
                .map(|current| PositionKey::of(&current.at))
                .collect()
        })
        .unwrap_or_default()
}

pub(super) fn check_evaluations(
    index: &DesignRecords<'_>,
    max_chain_depth: u64,
    findings: &mut Vec<Finding>,
) -> Result<(), CodecError> {
    let chains = ArenaChains::of_evaluations(&index.ir.design.evaluations);
    if let Some(refusal) = chains.refusal(max_chain_depth) {
        return Err(CodecError::ResourceLimit(refusal));
    }
    let mut keys: super::configurations::ConfigurationKeys<'_, (&str, OfKey<'_>), ()> =
        super::configurations::ConfigurationKeys::new([
            (
                cadmpeg_ir::report::check::Check::Design,
                cadmpeg_ir::rule_name!("design.evaluation-repeats-scope-configuration-evaluation"),
            ),
            (
                cadmpeg_ir::report::check::Check::Design,
                cadmpeg_ir::rule_name!("design.evaluation-names-no-configuration-scope"),
            ),
            (
                cadmpeg_ir::report::check::Check::Design,
                cadmpeg_ir::rule_name!(
                    "design.evaluation-states-no-configuration-scope-configurations"
                ),
            ),
        ]);
    for evaluation in &index.ir.design.evaluations {
        let id = evaluation.id.as_str();
        let scope = evaluation.scope.as_str();
        let design_scope = index.scopes.get(scope).copied();
        if design_scope.is_none() {
            super::missing_record(
                findings,
                id,
                scope,
                cadmpeg_ir::rule!(
                    "design.evaluation-scope-no-design-scope",
                    "evaluation's scope {scope} has no design scope"
                ),
            );
        }
        let configuration = evaluation
            .configuration
            .as_ref()
            .map(ConfigurationId::as_str);
        match (configuration, index.has_configurations(scope)) {
            (None, true) => super::error(
                findings,
                id,
                cadmpeg_ir::rule!(
                    "design.evaluation-states-no-configuration-scope-configurations",
                    "evaluation states no configuration, but its scope has configurations"
                ),
            ),
            (Some(configuration), false) => super::error(
                findings,
                id,
                cadmpeg_ir::rule!(
                    "design.evaluation-names-configuration-scope-none",
                    "evaluation names configuration {configuration}, but its scope has none"
                ),
            ),
            (Some(configuration), true) => {
                if !super::configurations::configuration_in_scope(
                    &index.configurations,
                    configuration,
                    Some(scope),
                ) {
                    super::missing_record(
                        findings,
                        id,
                        configuration, cadmpeg_ir::rule!("design.evaluation-names-no-configuration-scope", "evaluation names {configuration}, which is no configuration of its scope"),
                    );
                }
            }
            (None, false) => {}
        }
        let of = OfKey::of(&evaluation.of);
        let feature = match of {
            OfKey::State(position) => {
                check_position(index, position, id, findings);
                if matches!(
                    index.container_after(position),
                    Some(Container::Ordered {
                        rollback: Some(_),
                        ..
                    })
                ) {
                    super::error(
                        findings,
                        id,
                        cadmpeg_ir::rule!("design.evaluation-evaluates-state-ordered-container-rollback", "evaluation evaluates {position}, which is the state at that ordered container's rollback position"),
                    );
                }
                let active = design_scope.is_some_and(|s| {
                    s.active_configuration.as_ref().map(ConfigurationId::as_str) == configuration
                });
                let current_alias = evaluation.content.as_ref().is_some_and(|content| {
                    matches!(&content.base, StateBase::Current(base) if PositionKey::of(base) == position)
                        && content.delta == cadmpeg_ir::design::evaluation::StateDelta::default()
                });
                if active && current_positions(index, scope).contains(&position) && !current_alias {
                    super::error(
                        findings,
                        id,
                        cadmpeg_ir::rule!("design.evaluation-active-configuration-repeats-current-state", "evaluation of the active configuration repeats the current state at {position}"),
                    );
                }
                match position {
                    PositionKey::After(MemberKey::Feature(feature)) => Some(feature),
                    PositionKey::After(MemberKey::Container(_)) | PositionKey::Start(_) => None,
                }
            }
            OfKey::Tool(feature) => {
                if !index.features.contains_key(feature) {
                    super::missing_record(
                        findings,
                        id,
                        feature, cadmpeg_ir::rule!("design.evaluation-evaluates-tool-body-no-feature", "evaluation evaluates the tool body of {feature}, which is no feature of the design"),
                    );
                }
                Some(feature)
            }
        };
        if let OfKey::State(position) = of {
            let resultless = unordered_feature(index, position).filter(|feature| {
                is_stateless(index, feature, configuration) == Some(false)
                    && has_own_result(index, feature, configuration) == Some(false)
            });
            if let Some(member) = resultless {
                super::error(
                    findings,
                    id,
                    cadmpeg_ir::rule!("design.evaluation-after-member-without-result",
                        "evaluation evaluates {position}, but {} has no result of its own in the evaluation's configuration",
                        member.id.as_str()
                    ),
                );
            }
        }
        if let Some(feature) = feature.and_then(|feature| index.features.get(feature)) {
            if is_stateless(index, feature, configuration) == Some(true) {
                super::error(
                    findings,
                    id,
                    cadmpeg_ir::rule!("design.feature-stateless-evaluation-configuration-no-evaluation", 
                        "feature {} is stateless in the evaluation's configuration and has no evaluation there",
                        feature.id.as_str()
                    ),
                );
            } else if matches!(of, OfKey::Tool(_))
                && index
                    .definition_in(feature, configuration, None)
                    .is_some_and(|definition| {
                        builds_tool_body(&definition.operation) == Some(false)
                    })
            {
                super::error(
                    findings,
                    id,
                    cadmpeg_ir::rule!("design.evaluation-evaluates-tool-body-operation-evaluation", 
                        "evaluation evaluates the tool body of {}, whose operation in the evaluation's configuration builds none",
                        feature.id.as_str()
                    ),
                );
            }
        }
        keys.record_key(
            id,
            configuration,
            (scope, of),
            ("evaluation", "scope, configuration, and `of`"),
            findings,
        );
        let Some(content) = &evaluation.content else {
            if evaluation.status == EvaluationStatus::Current {
                super::error(
                    findings,
                    id,
                    cadmpeg_ir::rule!("design.evaluation-no-content-status-current-stale", "evaluation with no content has status `current`; it is `stale` or `failed`"),
                );
            }
            continue;
        };
        check_design_state_base(
            index,
            (id, Some(scope), "evaluation"),
            &content.base,
            |position, findings| {
                check_position(index, position, id, findings)
                    && check_resulting_position(index, position, id, findings)
            },
            design_state_base_rule,
            findings,
        );
        if chains.is_own_ancestor(id) {
            super::error(
                findings,
                id,
                cadmpeg_ir::rule!(
                    "design.evaluation-own-ancestor-through-state-bases",
                    "evaluation is its own ancestor through its state bases; bases form a forest"
                ),
            );
        }
    }
    Ok(())
}

fn design_state_base_rule(
    issue: StateBaseIssue,
) -> (
    cadmpeg_ir::report::check::Check,
    cadmpeg_ir::report::check::RuleName,
) {
    use cadmpeg_ir::report::check::Check;
    use cadmpeg_ir::rule_name;
    use StateBaseIssue::{Current, Empty, Fragment, Missing, Rollback};
    match issue {
        Rollback => (
            Check::Design,
            rule_name!("design.state-base-names-stated-rollback-position"),
        ),
        Current => (
            Check::Design,
            rule_name!("design.state-base-names-position-no-current"),
        ),
        Fragment => (
            Check::Design,
            rule_name!("design.fragment-does-not-hold-evaluation-base"),
        ),
        Missing => (
            Check::Design,
            rule_name!("design.state-base-no-evaluation-design"),
        ),
        Empty => (
            Check::Design,
            rule_name!("design.state-base-evaluation-no-content"),
        ),
    }
}

#[derive(Clone, Copy)]
pub(in crate::validate) enum StateBaseIssue {
    Rollback,
    Current,
    Fragment,
    Missing,
    Empty,
}

pub(in crate::validate) fn check_design_state_base(
    index: &DesignRecords<'_>,
    (id, scope, owner): (&str, Option<&str>, &'static str),
    base: &StateBase,
    position_valid: impl FnOnce(PositionKey<'_>, &mut Vec<Finding>) -> bool,
    rule_of: impl Fn(
        StateBaseIssue,
    ) -> (
        cadmpeg_ir::report::check::Check,
        cadmpeg_ir::report::check::RuleName,
    ),
    findings: &mut Vec<Finding>,
) {
    let emit =
        |findings: &mut Vec<Finding>, issue: StateBaseIssue, message: std::fmt::Arguments<'_>| {
            let (check, rule) = rule_of(issue);
            crate::validate::record_finding(
                findings,
                check,
                cadmpeg_ir::report::Severity::Error,
                Some(id),
                cadmpeg_ir::report::check::Ruled {
                    rule: &rule,
                    message,
                },
            );
        };
    match base {
        StateBase::Empty => {}
        StateBase::Current(position) => {
            let position = PositionKey::of(position);
            if !position_valid(position, findings) {
                return;
            }
            if matches!(position, PositionKey::After(MemberKey::Container(_)))
                && !index.at_unstated_rollback(position)
            {
                emit(
                    findings,
                    StateBaseIssue::Rollback,
                    format_args!(
                        "state base names {position}; a stated rollback position is spelled through its member"
                    ),
                );
            }
            let Some(scope) = scope else { return };
            let stated = index
                .scopes
                .get(scope)
                .is_none_or(|scope| scope.unstated.is_none());
            if stated && !current_positions(index, scope).contains(&position) {
                emit(
                    findings,
                    StateBaseIssue::Current,
                    format_args!(
                        "state base names {position}, which is the position of no current state of the {owner}'s scope"
                    ),
                );
            }
        }
        StateBase::Evaluation(base) => match index.evaluations.get(base.as_str()) {
            None if index.ir.fragment => emit(
                findings,
                StateBaseIssue::Fragment,
                format_args!(
                    "the fragment does not hold the {owner}'s base {}",
                    base.as_str()
                ),
            ),
            None => emit(
                findings,
                StateBaseIssue::Missing,
                format_args!(
                    "state base {} is no evaluation of the design",
                    base.as_str()
                ),
            ),
            Some(base) if base.content.is_none() => emit(
                findings,
                StateBaseIssue::Empty,
                format_args!(
                    "state base {} is an evaluation with no content",
                    base.id.as_str()
                ),
            ),
            Some(_) => {}
        },
    }
}

/// `CadIr::is_stateless(f, c)` (§5.4, D34, D35), decided where the document
/// states what decides it: the feature's `suppressed` resolves to true in
/// `configuration`, or the operation of the definition that applies there
/// cannot change a state. A suppression bound to a parameter resolves through
/// the parameter's value in `configuration`. `None` where the overrides of
/// `configuration` are not known.
pub(super) fn is_stateless(
    index: &DesignRecords<'_>,
    feature: &Feature,
    configuration: Option<&str>,
) -> Option<bool> {
    let scope = index.scope_of(MemberKey::Feature(feature.id.as_str()));
    let chain = index.configuration_chain(scope, configuration)?;
    let suppressed = chain
        .iter()
        .find_map(|configuration| {
            configuration
                .overrides
                .features
                .get(&feature.id)?
                .suppressed
        })
        .or_else(|| match feature.suppressed.as_ref()? {
            Dimension::Literal(value) => Some(*value),
            Dimension::Parameter(parameter) => parameters::boolean_in(index, &chain, parameter),
            Dimension::Negated(parameter) => {
                parameters::boolean_in(index, &chain, parameter).map(|value| !value)
            }
        });
    if suppressed == Some(true) {
        return Some(true);
    }
    let definition = index.definition_in(feature, configuration, None)?;
    Some(definition.operation.cannot_change_state())
}

pub(super) fn check_current_geometry(index: &DesignRecords<'_>, findings: &mut Vec<Finding>) {
    let ir = index.ir;
    let moved = index.moved_occurrences();
    let bodies: BTreeSet<&str> = ir
        .geometry
        .bodies
        .iter()
        .map(|body| body.id.as_str())
        .collect();
    let mut listed: BTreeMap<&str, usize> = BTreeMap::new();
    for scope in &ir.design.scopes {
        let entity = scope.definition.as_str();
        let spanned = index.spanned_definitions(entity);
        let marked = index.spans_marked(&spanned);
        let spanned: Vec<&ProductDefinition> = spanned
            .iter()
            .filter_map(|definition| index.definitions.get(definition).copied())
            .collect();
        let owned: BTreeSet<&str> = spanned
            .iter()
            .flat_map(|definition| definition.listed_bodies())
            .map(cadmpeg_ir::ids::BodyId::as_str)
            .collect();
        let mut posed: BTreeMap<&OccurrencePath, usize> = BTreeMap::new();
        let active = scope
            .active_configuration
            .as_ref()
            .map(ConfigurationId::as_str);
        for current in &scope.current {
            check_current_position(index, &current.at, entity, active, findings);
            for body in &current.bodies {
                let slot = listed.entry(body.as_str()).or_default();
                if let Some(next) = slot.checked_add(1_usize) {
                    *slot = next;
                }
                if !bodies.contains(body.as_str()) {
                    super::error(
                        findings,
                        entity,
                        cadmpeg_ir::rule!(
                            "design.current-state-lists-no-body-current",
                            "current state lists {}, which is no body of the current geometry",
                            body.as_str()
                        ),
                    );
                }
                if !marked && !owned.contains(body.as_str()) {
                    super::error(
                        findings,
                        entity,
                        cadmpeg_ir::rule!(
                            "design.current-body-must-owned-definition-scope",
                            "current body {} must be owned by a definition the scope spans",
                            body.as_str()
                        ),
                    );
                }
            }
            for path in current.poses.keys() {
                let slot = posed.entry(path).or_default();
                if let Some(next) = slot.checked_add(1_usize) {
                    *slot = next;
                }
                check_path(index, Some(entity), path, moved, entity, findings);
            }
        }
        for body in &scope.unproduced {
            let slot = listed.entry(body.as_str()).or_default();
            if let Some(next) = slot.checked_add(1_usize) {
                *slot = next;
            }
            if !bodies.contains(body.as_str()) {
                super::error(
                    findings,
                    entity,
                    cadmpeg_ir::rule!(
                        "design.unproduced-entry-must-body-current-geometry",
                        "unproduced entry {} must be a body of the current geometry",
                        body.as_str()
                    ),
                );
            }
            if !marked && !owned.contains(body.as_str()) {
                super::error(
                    findings,
                    entity,
                    cadmpeg_ir::rule!(
                        "design.unproduced-body-must-owned-definition-scope",
                        "unproduced body {} must be owned by a definition the scope spans",
                        body.as_str()
                    ),
                );
            }
        }
        let stated = scope.unstated.is_none();
        for body in index.unplaced_bodies(scope).into_iter().filter(|_| stated) {
            super::error(
                findings,
                body.as_str(),
                cadmpeg_ir::rule!("design.body-definition-scope-spans-belongs-no", "body of a definition scope {entity} spans belongs to no current state or unproduced set of that scope"),
            );
        }
        for count in posed.into_values() {
            if count > 1 {
                super::error(
                    findings,
                    entity,
                    cadmpeg_ir::rule!("design.instance-path-pose-current-states-scope", "an instance path has a pose in {count} current states of the scope; it has one in at most one"),
                );
            }
        }
    }
    for (body, count) in &listed {
        if *count > 1 {
            super::error(
                findings,
                body,
                cadmpeg_ir::rule!("design.body-belongs-current-states-unproduced-sets", "body belongs to {count} current states or unproduced sets; it belongs to exactly one"),
            );
        }
    }
    check_stored_features(index, findings);
}

/// A current state names an existing position, and one inside an ordered
/// container is at that container's rollback position: spelled through its
/// member where the rollback is stated, and as `After(Container(c))` where
/// it is not (§5.3). In an unordered container it is after a member that
/// has a result of its own in the active configuration.
fn check_current_position(
    index: &DesignRecords<'_>,
    at: &Position,
    entity: &str,
    active: Option<&str>,
    findings: &mut Vec<Finding>,
) {
    let at = PositionKey::of(at);
    if !check_position(index, at, entity, findings) {
        return;
    }
    if let Some(member) = unordered_feature(index, at) {
        if has_own_result(index, member, active) == Some(false) {
            super::error(
                findings,
                entity,
                cadmpeg_ir::rule!("design.current-state-after-member-without-result",
                    "current state is at {at}, but {} has no result of its own in the active configuration",
                    member.id.as_str()
                ),
            );
        }
    }
    if matches!(at, PositionKey::After(MemberKey::Container(_))) {
        if !index.at_unstated_rollback(at) {
            super::error(
                findings,
                entity,
                cadmpeg_ir::rule!("design.current-state-stated-rollback-position-spelled", 
                    "current state is at {at}; a stated rollback position is spelled through its member"
                ),
            );
        }
        return;
    }
    let Some(container) = index.container_of(at) else {
        return;
    };
    if let Some(rollback) = DesignRecords::rollback_position(container) {
        if rollback != at {
            super::error(
                findings,
                entity,
                cadmpeg_ir::rule!("design.current-state-not-rollback-position-container", 
                    "current state is at {at}, not at the rollback position of container {}, {rollback}",
                    container.id().as_str()
                ),
            );
        }
    }
}

/// A stored-geometry definition's tessellations exist, and a current state
/// after a feature whose definition in its scope's active configuration is
/// stored holds each body that definition names (§5.10).
fn check_stored_features(index: &DesignRecords<'_>, findings: &mut Vec<Finding>) {
    let ir = index.ir;
    let tessellations: BTreeMap<&str, &Meshed> = ir
        .model
        .tessellations
        .iter()
        .map(|tessellation| (tessellation.id.as_str(), &tessellation.of))
        .collect();
    for (holder, feature, definition) in ir.design.feature_definitions() {
        let FeatureOperation::Stored {
            tessellations: named,
            ..
        } = &definition.operation
        else {
            continue;
        };
        let scope = index.scope_of(MemberKey::Feature(feature));
        for tessellation in named {
            let id = tessellation.as_str();
            match tessellations.get(id) {
                None => super::missing_record(
                    findings,
                    holder,
                    id,
                    cadmpeg_ir::rule!(
                        "design.stored-feature-names-no-tessellation-model",
                        "stored feature names {id}, which is no tessellation of the model"
                    ),
                ),
                Some(Meshed::Definition { definition, .. }) => {
                    if scope.is_some_and(|scope| !index.may_span(scope, definition.as_str())) {
                        super::error(
                            findings,
                            holder,
                            cadmpeg_ir::rule!(
                                "design.stored-feature-tessellation-definition-not-spanned",
                                "stored feature names {id}, a mesh of {}, which the feature's scope does not span",
                                definition.as_str()
                            ),
                        );
                    }
                }
                Some(
                    Meshed::Body { .. }
                    | Meshed::Display { .. }
                    | Meshed::Presentation { .. }
                    | Meshed::Unresolved,
                ) => super::error(
                    findings,
                    holder,
                    cadmpeg_ir::rule!(
                        "design.stored-feature-tessellation-not-definition-mesh",
                        "stored feature names {id}, whose `of` is not `Definition`"
                    ),
                ),
            }
        }
    }
    for feature in &ir.design.features {
        let id = feature.id.as_str();
        let after = PositionKey::After(MemberKey::Feature(id));
        let Some(scope) = index
            .scope_of(MemberKey::Feature(id))
            .and_then(|scope| index.scopes.get(scope))
        else {
            continue;
        };
        let active = scope
            .active_configuration
            .as_ref()
            .map(ConfigurationId::as_str);
        let Some(FeatureOperation::Stored { bodies, .. }) = index
            .definition_in(feature, active, None)
            .map(|definition| &definition.operation)
        else {
            continue;
        };
        for current in scope
            .current
            .iter()
            .filter(|current| PositionKey::of(&current.at) == after)
        {
            for body in bodies.iter().flatten() {
                if !current.bodies.contains(body) {
                    super::error(
                        findings,
                        id,
                        cadmpeg_ir::rule!("design.stored-feature-names-no-body-current", "stored feature names {}, which is no body of the current state after it", body.as_str()),
                    );
                }
            }
        }
    }
}

#[cfg(test)]
mod tests;
