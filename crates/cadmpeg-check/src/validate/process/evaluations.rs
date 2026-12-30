// SPDX-License-Identifier: Apache-2.0
//! Toolpaths and process states (§7.3, §7.8, §7.9): their keys and
//! configurations, process state bases, content, and the design features
//! that process states name.

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;

use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::evaluation::EvaluationStatus;
use cadmpeg_ir::design::feature::{FeatureOperation, OperationFamily};
use cadmpeg_ir::design::ids::ConfigurationId;
use cadmpeg_ir::design::ids::MachiningFeatureId;
use cadmpeg_ir::design::state_chain::ArenaChains;
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::index::ModelIndex;
use cadmpeg_ir::process::state::{ProcessBase, ProcessState, ProcessStateOf};
use cadmpeg_ir::queries::design::MemberKey;
use cadmpeg_ir::queries::process::{setup_of_state, ProcessRecords};
use cadmpeg_ir::report::check::{Check, Finding, RuleName, Ruled};
use cadmpeg_ir::report::Severity;
use cadmpeg_ir::rule_name;

pub(super) fn check_evaluations(
    records: &ProcessRecords<'_>,
    max_chain_depth: u64,
    findings: &mut Vec<Finding>,
) -> Result<(), CodecError> {
    check_configuration_states(records, findings);
    check_toolpaths(records, findings);
    check_states(records, findings);
    check_chains(records, max_chain_depth, findings)?;
    check_material_removal(records, findings);
    Ok(())
}

fn configuration_of(
    records: &ProcessRecords<'_>,
    configuration: &str,
    scope: Option<&str>,
) -> bool {
    records
        .design
        .configurations
        .get(configuration)
        .is_some_and(|listed| scope.is_none_or(|scope| listed.scope.as_str() == scope))
}

/// `Operation.configuration_states` keys name configurations of the setup's
/// scope, and there is none for an operation whose `suppressed` binds a
/// parameter (§7.3).
fn check_configuration_states(records: &ProcessRecords<'_>, findings: &mut Vec<Finding>) {
    for operation in &records.ir.process.operations {
        if operation.configuration_states.is_empty() {
            continue;
        }
        let id = operation.id.as_str();
        if matches!(
            operation.suppressed,
            Some(Dimension::Parameter(_) | Dimension::Negated(_))
        ) {
            super::error(
                findings,
                id,
                cadmpeg_ir::rule!("process.operation-suppressed-binds-parameter-states-no", 
                    "operation's `suppressed` binds a parameter, so it states no configuration state"
                ),
            );
        }
        let scope = records
            .setup_of(id)
            .and_then(|setup| records.scope_of_setup(setup));
        for configuration in operation.configuration_states.keys() {
            if !configuration_of(records, configuration.as_str(), scope) {
                super::error(
                    findings,
                    id,
                    cadmpeg_ir::rule!("process.operation-configuration-state-names-no-configuration", 
                        "operation's configuration state names {}, which is no configuration of its setup's scope",
                        configuration.as_str()
                    ),
                );
            }
        }
    }
}

#[derive(Clone, Copy)]
enum KeyIssue {
    Repeat,
    Scope,
    Mixed,
}

struct ConfigurationKeys<'a, K: Ord, O: Ord> {
    keys: BTreeMap<(K, Option<&'a str>), &'a str>,
    keyed: BTreeMap<O, (bool, bool, &'a str)>,
    noun: &'static str,
    rule_of: fn(KeyIssue) -> (Check, RuleName),
}

impl<'a, K: Ord, O: Ord> ConfigurationKeys<'a, K, O> {
    fn new(noun: &'static str, rule_of: fn(KeyIssue) -> (Check, RuleName)) -> Self {
        Self {
            keys: BTreeMap::new(),
            keyed: BTreeMap::new(),
            noun,
            rule_of,
        }
    }

    fn emit(
        &self,
        findings: &mut Vec<Finding>,
        entity: &str,
        issue: KeyIssue,
        message: std::fmt::Arguments<'_>,
    ) {
        let (check, rule) = (self.rule_of)(issue);
        crate::validate::record_finding(
            findings,
            check,
            Severity::Error,
            Some(entity),
            Ruled {
                rule: &rule,
                message,
            },
        );
    }

    fn record(
        &mut self,
        records: &ProcessRecords<'_>,
        id: &'a str,
        key: K,
        owner: O,
        (configuration, scope): (Option<&'a str>, Option<&str>),
        repeat_what: &str,
        findings: &mut Vec<Finding>,
    ) {
        let noun = self.noun;
        if let Some(first) = self.keys.insert((key, configuration), id) {
            self.emit(
                findings,
                id,
                KeyIssue::Repeat,
                format_args!("{noun} repeats the {repeat_what} of {noun} {first}"),
            );
        }
        let seen = self.keyed.entry(owner).or_insert((false, false, id));
        match configuration {
            None => seen.0 = true,
            Some(configuration) => {
                seen.1 = true;
                if !configuration_of(records, configuration, scope) {
                    self.emit(
                        findings,
                        id,
                        KeyIssue::Scope,
                        format_args!(
                            "{noun} names {configuration}, which is no configuration of its setup's scope"
                        ),
                    );
                }
            }
        }
    }

    fn finish(
        self,
        message: &str,
        use_owner: impl Fn(&O, &'a str) -> &'a str,
        findings: &mut Vec<Finding>,
    ) {
        let (check, rule) = (self.rule_of)(KeyIssue::Mixed);
        for (owner, (unkeyed, keyed, id)) in self.keyed {
            if unkeyed && keyed {
                crate::validate::record_finding(
                    findings,
                    check,
                    Severity::Error,
                    Some(use_owner(&owner, id)),
                    Ruled {
                        rule: &rule,
                        message: format_args!("{message}"),
                    },
                );
            }
        }
    }
}

fn toolpath_key_rule(issue: KeyIssue) -> (Check, RuleName) {
    match issue {
        KeyIssue::Repeat => (
            Check::Process,
            rule_name!("process.toolpath-repeats-operation-feature-configuration-toolpath"),
        ),
        KeyIssue::Scope => (
            Check::Process,
            rule_name!("process.toolpath-names-no-configuration-setup-scope"),
        ),
        KeyIssue::Mixed => (
            Check::Process,
            rule_name!("process.operation-toolpaths-keyed-no-configuration-toolpaths"),
        ),
    }
}

fn state_key_rule(issue: KeyIssue) -> (Check, RuleName) {
    match issue {
        KeyIssue::Repeat => (
            Check::Process,
            rule_name!("process.process-state-repeats-configuration-process-state"),
        ),
        KeyIssue::Scope => (
            Check::Process,
            rule_name!("process.process-state-names-no-configuration-setup"),
        ),
        KeyIssue::Mixed => (
            Check::Process,
            rule_name!("process.process-states-one-keyed-no-configuration"),
        ),
    }
}

/// At most one toolpath per (`operation`, `feature`, `configuration`); for
/// one operation, toolpaths keyed `None` and keyed `Some` do not both occur;
/// a configuration names one of the setup's scope (§7.8).
fn check_toolpaths(records: &ProcessRecords<'_>, findings: &mut Vec<Finding>) {
    let mut keys = ConfigurationKeys::new("toolpath", toolpath_key_rule);
    for toolpath in &records.ir.process.toolpaths {
        let operation = toolpath.operation.as_str();
        let feature = toolpath.feature.as_ref().map(MachiningFeatureId::as_str);
        let configuration = toolpath.configuration.as_ref().map(ConfigurationId::as_str);
        let scope = records
            .setup_of(operation)
            .and_then(|setup| records.scope_of_setup(setup));
        keys.record(
            records,
            toolpath.id.as_str(),
            (operation, feature),
            operation,
            (configuration, scope),
            "operation, feature, and configuration",
            findings,
        );
    }
    keys.finish(
        "operation has toolpaths keyed by no configuration and toolpaths keyed by one",
        |operation, _| operation,
        findings,
    );
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum OfKey<'a> {
    Stock(&'a str),
    After(&'a str),
    Removal(&'a str),
}

impl<'a> OfKey<'a> {
    fn of(of: &'a ProcessStateOf) -> Self {
        match of {
            ProcessStateOf::Stock(setup) => Self::Stock(setup.as_str()),
            ProcessStateOf::After(operation) => Self::After(operation.as_str()),
            ProcessStateOf::Removal(operation) => Self::Removal(operation.as_str()),
        }
    }
}

/// The per-state rules of §7.9: the state's `of` resolves; at most one state
/// per (`of`, configuration), and keyed `None` and `Some` do not both occur
/// for one `of`; a configuration names one of the setup's scope; a base
/// names a state with content; a state with no content is `Stale` or
/// `Failed` or carries a `feature`; `feature` occurs only on a `Removal`
/// state and names a feature of the setup's scope.
fn check_states(records: &ProcessRecords<'_>, findings: &mut Vec<Finding>) {
    let ir = records.ir;
    let mut keys = ConfigurationKeys::new("process state", state_key_rule);
    for state in &ir.process.states {
        let id = state.id.as_str();
        let of = OfKey::of(&state.of);
        let (exists, target, what) = match of {
            OfKey::Stock(setup) => (records.setups.contains_key(setup), setup, "setup"),
            OfKey::After(operation) | OfKey::Removal(operation) => (
                records.operations.contains_key(operation),
                operation,
                "operation",
            ),
        };
        if !exists {
            super::error(
                findings,
                id,
                cadmpeg_ir::rule!(
                    "process.process-state-no",
                    "process state is of {target}, which is no {what}"
                ),
            );
        }
        let setup = setup_of_state(records, state);
        let scope = setup.and_then(|setup| records.scope_of_setup(setup));
        let configuration = state.configuration.as_ref().map(ConfigurationId::as_str);
        keys.record(
            records,
            id,
            of,
            of,
            (configuration, scope),
            "`of` and configuration",
            findings,
        );
        if let Some(feature) = &state.feature {
            check_state_feature(records, state, feature.as_str(), scope, findings);
        }
        match &state.content {
            None => {
                if state.status == EvaluationStatus::Current && state.feature.is_none() {
                    super::error(
                        findings,
                        id,
                        cadmpeg_ir::rule!("process.process-state-no-content-no-feature", 
                            "process state with no content and no feature has status `current`; it is `stale` or `failed`"
                        ),
                    );
                }
            }
            Some(content) => check_base(records, ir, id, &content.base, scope, findings),
        }
    }
    keys.finish(
        "process states of one `of` are keyed by no configuration and by one",
        |_, id| id,
        findings,
    );
}

fn is_material_removal(definition: &cadmpeg_ir::design::feature::FeatureDefinition) -> bool {
    matches!(
        &definition.operation,
        FeatureOperation::MaterialRemoval
            | FeatureOperation::Unresolved {
                family: OperationFamily::MaterialRemoval,
                ..
            }
    )
}

fn check_state_feature(
    records: &ProcessRecords<'_>,
    state: &ProcessState,
    feature: &str,
    scope: Option<&str>,
    findings: &mut Vec<Finding>,
) {
    let id = state.id.as_str();
    if !matches!(state.of, ProcessStateOf::Removal(_)) {
        super::error(
            findings,
            id,
            cadmpeg_ir::rule!(
                "process.process-state-names-feature-only-removal",
                "process state names feature {feature}, but only a `removal` state names one"
            ),
        );
    }
    let in_scope = records.design.features.contains_key(feature)
        && scope.is_none_or(|scope| {
            records.design.scope_of(MemberKey::Feature(feature)) == Some(scope)
        });
    if !in_scope {
        super::error(
            findings,
            id,
            cadmpeg_ir::rule!(
                "process.process-state-names-no-feature-setup",
                "process state names {feature}, which is no feature of its setup's scope"
            ),
        );
    }
    if let Some(record) = records.design.features.get(feature) {
        let configuration = state.configuration.as_ref().map(ConfigurationId::as_str);
        let Some(definition) = records.design.definition_in(record, configuration, None) else {
            return;
        };
        if !is_material_removal(definition) {
            super::error(
                findings,
                id,
                cadmpeg_ir::rule!(
                    "process.process-state-names-no-materialremoval-feature",
                    "process state names {feature}, which is no `MaterialRemoval` feature"
                ),
            );
        }
    }
}

fn check_base(
    records: &ProcessRecords<'_>,
    ir: &CadIr,
    id: &str,
    base: &ProcessBase,
    scope: Option<&str>,
    findings: &mut Vec<Finding>,
) {
    match base {
        ProcessBase::State(base) => match records.states.get(base.as_str()) {
            None if ir.fragment => super::error(
                findings,
                id,
                cadmpeg_ir::rule!(
                    "process.fragment-does-not-hold-process-state",
                    "the fragment does not hold the process state's base {}",
                    base.as_str()
                ),
            ),
            None => super::error(
                findings,
                id,
                cadmpeg_ir::rule!(
                    "process.state-base-no-process-state",
                    "state base {} is no process state",
                    base.as_str()
                ),
            ),
            Some(base) if base.content.is_none() => super::error(
                findings,
                id,
                cadmpeg_ir::rule!(
                    "process.state-base-process-state-no-content",
                    "state base {} is a process state with no content",
                    base.id.as_str()
                ),
            ),
            Some(_) => {}
        },
        ProcessBase::Design(base) => {
            use crate::validate::design::evaluations as eval;
            eval::check_design_state_base(
                &records.design,
                (id, scope, "setup"),
                base,
                |position, findings| {
                    super::as_process(findings, |findings| {
                        eval::check_position(&records.design, position, id, findings)
                            && eval::check_resulting_position(
                                &records.design,
                                position,
                                id,
                                findings,
                            )
                    })
                },
                process_state_base_rule,
                findings,
            );
        }
    }
}

fn process_state_base_rule(
    issue: crate::validate::design::evaluations::StateBaseIssue,
) -> (
    cadmpeg_ir::report::check::Check,
    cadmpeg_ir::report::check::RuleName,
) {
    use crate::validate::design::evaluations::StateBaseIssue::{
        Current, Empty, Fragment, Missing, Rollback,
    };
    use cadmpeg_ir::report::check::Check;
    use cadmpeg_ir::rule_name;
    match issue {
        Rollback => (
            Check::Process,
            rule_name!("process.state-base-names-stated-rollback-position"),
        ),
        Current => (
            Check::Process,
            rule_name!("process.state-base-names-position-no-current"),
        ),
        Fragment => (
            Check::Process,
            rule_name!("process.fragment-does-not-hold-process-state"),
        ),
        Missing => (
            Check::Process,
            rule_name!("process.state-base-no-evaluation-design"),
        ),
        Empty => (
            Check::Process,
            rule_name!("process.state-base-evaluation-no-content"),
        ),
    }
}

/// Process bases form a forest (§7.9). A chain of bases, counted through the
/// evaluations it rests on, longer than the caller's ceiling refuses the
/// session (§2.5).
fn check_chains(
    records: &ProcessRecords<'_>,
    max_chain_depth: u64,
    findings: &mut Vec<Finding>,
) -> Result<(), CodecError> {
    let evaluations = ArenaChains::of_evaluations(&records.ir.design.evaluations);
    let states = ArenaChains::of_process_states(&records.ir.process.states, &evaluations);
    for id in states.own_ancestors() {
        super::error(
            findings,
            id,
            cadmpeg_ir::rule!(
                "process.process-state-own-ancestor-through-state",
                "process state is its own ancestor through its state bases; bases form a forest"
            ),
        );
    }
    match states.refusal(max_chain_depth) {
        Some(refusal) => Err(CodecError::ResourceLimit(refusal)),
        None => Ok(()),
    }
}

/// The `Removal` process states whose `feature` names one `MaterialRemoval`
/// feature are states of one operation (§7.9, D49).
fn check_material_removal(records: &ProcessRecords<'_>, findings: &mut Vec<Finding>) {
    let mut named: BTreeMap<&str, BTreeSet<&str>> = BTreeMap::new();
    for state in &records.ir.process.states {
        if let (ProcessStateOf::Removal(operation), Some(feature)) = (&state.of, &state.feature) {
            let configuration = state.configuration.as_ref().map(ConfigurationId::as_str);
            let removal = records
                .design
                .features
                .get(feature.as_str())
                .and_then(|listed| records.design.definition_in(listed, configuration, None))
                .is_some_and(is_material_removal);
            if removal {
                named
                    .entry(feature.as_str())
                    .or_default()
                    .insert(operation.as_str());
            }
        }
    }
    for (feature, operations) in named {
        if operations.len() > 1 {
            super::error(
                findings,
                feature,
                cadmpeg_ir::rule!(
                    "process.material-removal-feature-named-removal-states",
                    "material-removal feature is named by removal states of {} operations: {}",
                    operations.len(),
                    operations.into_iter().collect::<Vec<_>>().join(", ")
                ),
            );
        }
    }
}

/// Each stored process state, resolved through its chain of bases, is
/// closed, and its entries name what it holds (§5.4, §7.9).
pub(super) fn check_resolved_states<'a>(
    ctx: &DecodeContext<'_>,
    records: &ProcessRecords<'a>,
    ids: &ModelIndex<'_>,
    extent: Option<&cadmpeg_ir::queries::ExtentIndex<'a>>,
    findings: &mut Vec<Finding>,
) -> Result<(), CodecError> {
    crate::validate::design::resolved::check_process_states(
        ctx,
        &records.design,
        ids,
        extent,
        |state| setup_of_state(records, state).and_then(|setup| records.scope_of_setup(setup)),
        cadmpeg_core::parallelism(),
        findings,
    )
}

#[cfg(test)]
mod tests;
