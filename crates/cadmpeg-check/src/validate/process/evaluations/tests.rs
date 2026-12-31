// SPDX-License-Identifier: Apache-2.0

use crate::test_support::findings_under;
use cadmpeg_core::decode::{DecodePolicy, LimitScope, ResourceLimit};
use cadmpeg_core::CodecError;

use crate::validate::process::fixture::{
    assert_error, assert_no_process_finding, process_findings,
};
use cadmpeg_ir::design::dimension::{Dimension, ParamRef};
use cadmpeg_ir::design::evaluation::{EvaluationStatus, StateBase};
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::process::state::{ProcessBase, ProcessStateOf};
use cadmpeg_ir::report::check::Check;
use cadmpeg_ir::report::Severity;
use cadmpeg_ir::test_support::process::{document, id, state};

#[test]
fn toolpath_keys_are_unique_and_keyed_one_way_per_operation() {
    let mut ir = document();
    let mut twin = ir.process.toolpaths[0].clone();
    twin.id = id("toolpath", "twin");
    ir.process.toolpaths.push(twin);
    assert_error(
        &ir,
        "process.toolpath-repeats-operation-feature-configuration-toolpath",
    );

    let mut ir = document();
    let mut keyed = ir.process.toolpaths[0].clone();
    keyed.id = id("toolpath", "nb");
    keyed.configuration = Some(cadmpeg_ir::test_support::design::id(
        "configuration",
        "base",
    ));
    ir.process.toolpaths.insert(0, keyed);
    assert_error(
        &ir,
        "process.operation-toolpaths-keyed-no-configuration-toolpaths",
    );

    let mut ir = document();
    ir.process.toolpaths[0].configuration = Some(cadmpeg_ir::test_support::design::id(
        "configuration",
        "missing",
    ));
    assert_error(&ir, "process.toolpath-names-no-configuration-setup-scope");
}

#[test]
fn configuration_states_name_configurations_of_the_scope() {
    let mut ir = document();
    ir.process.operations[2].configuration_states.insert(
        cadmpeg_ir::test_support::design::id("configuration", "large"),
        true,
    );
    assert_no_process_finding(&ir);
    ir.process.operations[2].configuration_states.insert(
        cadmpeg_ir::test_support::design::id("configuration", "missing"),
        true,
    );
    assert_error(
        &ir,
        "process.operation-configuration-state-names-no-configuration",
    );

    let mut ir = document();
    ir.process.operations[2].configuration_states.insert(
        cadmpeg_ir::test_support::design::id("configuration", "large"),
        true,
    );
    ir.process.operations[2].suppressed = Some(Dimension::Parameter(ParamRef::Process(id(
        "parameter",
        "depth",
    ))));
    assert_error(
        &ir,
        "process.operation-suppressed-binds-parameter-states-no",
    );
}

#[test]
fn process_state_keys_are_unique_and_keyed_one_way_per_of() {
    let mut ir = document();
    let mut twin = ir.process.states[1].clone();
    twin.id = id("state", "twin");
    ir.process.states.push(twin);
    assert_error(
        &ir,
        "process.process-state-repeats-configuration-process-state",
    );

    let mut ir = document();
    let mut keyed = ir.process.states[1].clone();
    keyed.id = id("state", "stock-base");
    keyed.configuration = Some(cadmpeg_ir::test_support::design::id(
        "configuration",
        "base",
    ));
    ir.process.states.insert(1, keyed);
    assert_error(&ir, "process.process-states-one-keyed-no-configuration");

    let mut ir = document();
    ir.process.states[1].of = ProcessStateOf::Stock(id("setup", "missing"));
    assert_error(&ir, "process.process-state-no");
}

#[test]
fn process_bases_resolve_to_states_with_content() {
    let mut ir = document();
    ir.process.states[0] = state(
        "after-mill",
        ProcessStateOf::After(id("operation", "mill")),
        ProcessBase::State(id("state", "missing")),
    );
    assert_error(&ir, "process.state-base-no-process-state");

    let mut ir = document();
    ir.process.states[1].content = None;
    ir.process.states[1].status = EvaluationStatus::Stale;
    assert_error(&ir, "process.state-base-process-state-no-content");

    let mut ir = document();
    ir.process.states[1].content = None;
    assert_error(&ir, "process.process-state-no-content-no-feature");

    let mut ir = document();
    if let Some(content) = &mut ir.process.states[1].content {
        content.base = ProcessBase::Design(StateBase::Current(
            cadmpeg_ir::test_support::design::after("extrude"),
        ));
    }
    assert_error(&ir, "process.state-base-names-position-no-current");

    let mut ir = document();
    if let Some(content) = &mut ir.process.states[1].content {
        content.base = ProcessBase::Design(StateBase::Evaluation(
            cadmpeg_ir::test_support::design::id("evaluation", "after-extrude"),
        ));
    }
    assert_no_process_finding(&ir);
    if let Some(content) = &mut ir.process.states[1].content {
        content.base = ProcessBase::Design(StateBase::Evaluation(
            cadmpeg_ir::test_support::design::id("evaluation", "large-after-fillet"),
        ));
    }
    assert_error(&ir, "process.state-base-evaluation-no-content");
}

#[test]
fn process_bases_form_a_forest_within_the_reader_ceiling() {
    let mut ir = document();
    if let Some(content) = &mut ir.process.states[1].content {
        content.base = ProcessBase::State(id("state", "after-mill"));
    }
    assert_error(&ir, "process.process-state-own-ancestor-through-state");

    let mut policy = DecodePolicy::default();
    policy.limits.max_state_chain_depth = 8;
    let ceiling = policy.limits.max_state_chain_depth;
    let mut ir = document();
    ir.process.states.clear();
    let key = |at: u64| format!("{at:05}");
    for at in 1..=ceiling + 1 {
        let base = if at == 1 {
            ProcessBase::Design(StateBase::Empty)
        } else {
            ProcessBase::State(id("state", &key(at - 1)))
        };
        let mut chained = state(&key(at), ProcessStateOf::Stock(id("setup", "1")), base);
        chained.configuration = Some(cadmpeg_ir::test_support::design::id(
            "configuration",
            &key(at),
        ));
        ir.process.states.push(chained);
    }
    let refusal = findings_under(&ir, &policy, Check::Process).unwrap_err();
    assert!(
        matches!(
            refusal,
            CodecError::ResourceLimit(ResourceLimit {
                scope: LimitScope::Session,
                limit,
                ..
            }) if limit == ceiling
        ),
        "{refusal:?}"
    );
    ir.process.states.pop();
    assert!(findings_under(&ir, &policy, Check::Process).is_ok());
}

#[test]
fn a_state_feature_is_a_removal_states_feature_of_the_scope() {
    let mut ir = document();
    ir.process.states[0].feature = Some(cadmpeg_ir::test_support::design::feature("extrude"));
    assert_error(&ir, "process.process-state-names-feature-only-removal");

    let mut ir = document();
    ir.process.states.insert(
        1,
        state(
            "removal",
            ProcessStateOf::Removal(id("operation", "mill")),
            ProcessBase::Design(StateBase::Empty),
        ),
    );
    ir.process.states[1].content = None;
    ir.process.states[1].feature = Some(cadmpeg_ir::test_support::design::feature("extrude"));
    ir.design.features[0].definition.operation = FeatureOperation::MaterialRemoval;
    assert_no_process_finding(&ir);
    ir.process.states[1].feature = Some(cadmpeg_ir::test_support::design::feature("missing"));
    assert_error(&ir, "process.process-state-names-no-feature-setup");
}

#[test]
fn a_material_removal_feature_is_named_by_removal_states_of_one_operation() {
    let mut ir = document();
    ir.design.features[0].definition.operation = FeatureOperation::MaterialRemoval;
    for (key, operation) in [("removal-drill", "drill"), ("removal-mill", "mill")] {
        let mut removal = state(
            key,
            ProcessStateOf::Removal(id("operation", operation)),
            ProcessBase::Design(StateBase::Empty),
        );
        removal.content = None;
        removal.feature = Some(cadmpeg_ir::test_support::design::feature("extrude"));
        ir.process.states.push(removal);
    }
    ir.process
        .states
        .sort_by(|left, right| left.id.as_str().cmp(right.id.as_str()));
    assert_error(&ir, "process.material-removal-feature-named-removal-states");
}

#[test]
fn removal_states_of_one_operation_in_several_configurations_name_one_feature() {
    let mut ir = document();
    ir.design.features[0].definition.operation = FeatureOperation::MaterialRemoval;
    for (key, configuration) in [("removal-base", "base"), ("removal-large", "large")] {
        let mut removal = state(
            key,
            ProcessStateOf::Removal(id("operation", "mill")),
            ProcessBase::Design(StateBase::Empty),
        );
        removal.configuration = Some(cadmpeg_ir::test_support::design::id(
            "configuration",
            configuration,
        ));
        removal.content = None;
        removal.feature = Some(cadmpeg_ir::test_support::design::feature("extrude"));
        ir.process.states.push(removal);
    }
    ir.process
        .states
        .sort_by(|left, right| left.id.as_str().cmp(right.id.as_str()));
    assert_no_process_finding(&ir);
}

#[test]
fn a_resolved_process_state_names_what_it_holds() {
    let mut ir = document();
    if let Some(content) = &mut ir.process.states[1].content {
        content.delta.owners.insert(
            cadmpeg_ir::test_support::design::id("body", "missing"),
            Some(cadmpeg_ir::test_support::design::id("definition", "part")),
        );
    }
    assert_error(&ir, "design.owner-entry-names-no-body-resolved");
}

#[test]
fn a_process_state_meets_the_rules_of_one_topology() {
    let mut ir = document();
    let first = ir.geometry.coedges[0].clone();
    let other = ir
        .geometry
        .coedges
        .iter()
        .find(|coedge| coedge.edge != first.edge)
        .unwrap()
        .id
        .clone();
    let mut crossing = first.clone();
    crossing.radial_next = other;
    let stock = ir
        .process
        .states
        .iter()
        .position(|state| state.id.as_str().ends_with("#stock"))
        .unwrap();
    if let Some(content) = &mut ir.process.states[stock].content {
        content.delta.records.coedges.push(crossing);
    }
    let found: Vec<_> = process_findings(&ir)
        .into_iter()
        .filter(|finding| {
            finding.rule.as_str() == "topology.radial-ring-crosses-edges"
                && finding.related.iter().any(|id| id == first.id.as_str())
        })
        .collect();
    assert_eq!(found.len(), 1, "{found:#?}");
    assert_eq!(found[0].severity, Severity::Error);
    assert_eq!(
        found[0].entity.as_deref(),
        Some(ir.process.states[stock].id.as_str())
    );
    assert_eq!(found[0].related, [first.id.as_str()]);
}

#[test]
fn a_removal_states_feature_is_a_material_removal_feature() {
    let removal = |operation: FeatureOperation| {
        let mut ir = document();
        ir.design.features[0].definition.operation = operation;
        ir.process.states.insert(
            1,
            state(
                "removal",
                ProcessStateOf::Removal(id("operation", "mill")),
                ProcessBase::Design(StateBase::Empty),
            ),
        );
        ir.process.states[1].content = None;
        ir.process.states[1].feature = Some(cadmpeg_ir::test_support::design::feature("extrude"));
        ir
    };
    assert_error(
        &removal(FeatureOperation::Unresolved {
            family: cadmpeg_ir::design::feature::OperationFamily::Extrude,
            native_options: cadmpeg_ir::design::options::NativeOptions::new(),
            source_settings: cadmpeg_ir::design::options::NativeOptions::new(),
        }),
        "process.process-state-names-no-materialremoval-feature",
    );
    assert_no_process_finding(&removal(FeatureOperation::MaterialRemoval));
}

#[test]
fn a_process_state_base_in_an_unstated_scope_skips_missing_current() {
    let mut ir = document();
    ir.design.scopes[0].unstated = Some(cadmpeg_ir::topology::Unstated::Members);
    if let Some(content) = &mut ir.process.states[1].content {
        content.base = ProcessBase::Design(StateBase::Current(
            cadmpeg_ir::test_support::design::after("extrude"),
        ));
    }
    assert!(
        !process_findings(&ir)
            .iter()
            .any(|finding| finding.rule.as_str() == "process.state-base-names-position-no-current"),
        "{:#?}",
        process_findings(&ir)
    );
}

#[test]
fn an_unresolved_material_removal_feature_is_named_by_one_operation() {
    let mut ir = document();
    ir.design.features[0].definition.operation = FeatureOperation::Unresolved {
        family: cadmpeg_ir::design::feature::OperationFamily::MaterialRemoval,
        native_options: cadmpeg_ir::design::options::NativeOptions::new(),
        source_settings: cadmpeg_ir::design::options::NativeOptions::new(),
    };
    for (key, operation) in [("removal-drill", "drill"), ("removal-mill", "mill")] {
        let mut removal = state(
            key,
            ProcessStateOf::Removal(id("operation", operation)),
            ProcessBase::Design(StateBase::Empty),
        );
        removal.content = None;
        removal.feature = Some(cadmpeg_ir::test_support::design::feature("extrude"));
        ir.process.states.push(removal);
    }
    ir.process
        .states
        .sort_by(|left, right| left.id.as_str().cmp(right.id.as_str()));
    assert_error(&ir, "process.material-removal-feature-named-removal-states");
}

#[test]
fn a_configuration_overridden_material_removal_feature_is_named_by_one_operation() {
    use cadmpeg_ir::design::configuration::FeatureStateOverride;
    let mut ir = document();
    let feature_id = cadmpeg_ir::test_support::design::feature("extrude");
    ir.design.features[0].definition.operation = FeatureOperation::Unresolved {
        family: cadmpeg_ir::design::feature::OperationFamily::Extrude,
        native_options: cadmpeg_ir::design::options::NativeOptions::new(),
        source_settings: cadmpeg_ir::design::options::NativeOptions::new(),
    };
    let mut overridden = ir.design.features[0].definition.clone();
    overridden.operation = FeatureOperation::MaterialRemoval;
    ir.design.configurations[0].overrides.features.insert(
        feature_id.clone(),
        FeatureStateOverride {
            definition: Some(overridden),
            ..FeatureStateOverride::new()
        },
    );
    let config_id = ir.design.configurations[0].id.clone();
    for (key, operation) in [("removal-drill", "drill"), ("removal-mill", "mill")] {
        let mut removal = state(
            key,
            ProcessStateOf::Removal(id("operation", operation)),
            ProcessBase::Design(StateBase::Empty),
        );
        removal.configuration = Some(config_id.clone());
        removal.content = None;
        removal.feature = Some(feature_id.clone());
        ir.process.states.push(removal);
    }
    ir.process
        .states
        .sort_by(|left, right| left.id.as_str().cmp(right.id.as_str()));
    assert_error(&ir, "process.material-removal-feature-named-removal-states");
}
