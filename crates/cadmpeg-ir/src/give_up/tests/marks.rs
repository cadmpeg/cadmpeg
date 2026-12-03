// SPDX-License-Identifier: Apache-2.0
//! What a record with the mark `unstated` loses with a record it lists (§5.6).

use std::collections::{BTreeMap, BTreeSet};

use super::{assert_no_dangling_reference, lose, run, seed};
use crate::topology::Unstated;
use crate::CadIr;

/// A scope that loses roots keeps its other roots in their order.
#[test]
fn a_scope_that_loses_a_root_keeps_its_other_roots() {
    use crate::design::container::{Container, UnorderedKind};
    use crate::design::scope::DesignScope;
    use crate::validate::design::fixture::id;

    let group = |key: &str| Container::Unordered {
        name: None,
        id: id("container", key),
        kind: UnorderedKind::Group,
        members: BTreeSet::new(),
    };
    let mut ir = crate::validate::design::fixture::document();
    let part: String = id("definition", "part");
    let timeline: String = id("container", "timeline");
    let shown: String = id("container", "shown");
    let features = ir.design.features.clone();
    ir.design.containers.push(group("shown"));
    ir.design
        .scopes
        .iter_mut()
        .find(|scope| scope.definition.as_str() == part)
        .expect("the fixture's scope")
        .roots
        .push(id("container", "shown"));
    ir.finalize();
    assert_no_dangling_reference(&ir);

    let outcome = lose(&mut ir, &seed("design", "containers", &shown));
    assert!(outcome.dropped.is_empty(), "{outcome:?}");
    assert_eq!(outcome.marked, BTreeSet::from([part.clone()]));
    let scope = ir
        .design
        .scopes
        .iter()
        .find(|scope| scope.definition.as_str() == part)
        .expect("the scope stays");
    let roots: Vec<&str> = scope
        .roots
        .iter()
        .map(crate::design::ids::ContainerId::as_str)
        .collect();
    assert_eq!(roots, [timeline.as_str()]);
    assert_eq!(ir.design.features, features);
    assert_no_dangling_reference(&ir);

    let mut ir = crate::validate::design::fixture::document();
    let other: String = id("definition", "other");
    ir.design.containers.push(group("other"));
    ir.design.scopes.push(DesignScope {
        definition: id("definition", "other"),
        roots: vec![id("container", "other")],
        active_configuration: None,
        active_arrangements: BTreeSet::new(),
        occurrences: BTreeMap::new(),
        current: Vec::new(),
        unproduced: BTreeSet::new(),
        unstated: None,
    });
    ir.finalize();
    let outcome = lose(
        &mut ir,
        &seed("design", "containers", &id::<String>("container", "other")),
    );
    assert!(outcome.dropped.is_empty(), "{outcome:?}");
    assert_eq!(outcome.marked, BTreeSet::from([other.clone()]));
    assert!(ir
        .design
        .scopes
        .iter()
        .any(|scope| scope.definition.as_str() == other
            && scope.roots.is_empty()
            && scope.unstated == Some(Unstated::Members)));
}

/// The Error findings of `ir`.
fn error_messages(ir: &CadIr) -> Vec<String> {
    crate::validate::validate_neutral(ir, Vec::new())
        .expect("validation runs")
        .findings
        .into_iter()
        .filter(|finding| finding.severity >= crate::report::Severity::Error)
        .map(|finding| finding.message)
        .collect()
}

/// A scope and a configuration that lose a configuration keep the rest of
/// what they state, and say that they do not state all of it.
#[test]
fn a_lost_configuration_marks_its_scope_and_the_configurations_it_is_the_parent_of() {
    use crate::validate::design::fixture::{document, id};

    let mut ir = document();
    let before = ir.clone();
    let base: String = id("configuration", "base");
    let outcome = lose(&mut ir, &seed("design", "configurations", &base));
    assert_eq!(
        outcome.dropped,
        BTreeSet::from([id("evaluation", "after-extrude")])
    );
    assert_eq!(
        outcome.marked,
        BTreeSet::from([id("definition", "part"), id("configuration", "large")])
    );
    let mut expected = before.design.clone();
    expected.evaluations.remove(0);
    expected.configurations.remove(0);
    expected.configurations[0].parent = None;
    expected.configurations[0].unstated = Some(Unstated::Members);
    expected.scopes[0].active_configuration = None;
    expected.scopes[0].unstated = Some(Unstated::Members);
    assert_eq!(ir.design, expected);
    assert_eq!(error_messages(&ir), Vec::<String>::new());
}

/// A definition that loses an occurrence keeps its other values, and the
/// occurrence's prototype keeps all of its own.
#[test]
fn a_lost_occurrence_marks_the_definition_that_owns_it() {
    use crate::validate::design::fixture::id;

    let mut ir = crate::validate::design::fixture::document();
    let placed: crate::ids::OccurrenceId = id("occurrence", "placed");
    let owner = ir
        .model
        .product_definitions
        .iter()
        .position(crate::products::ProductDefinition::is_root)
        .expect("the document's root");
    ir.model.product_definitions[owner]
        .occurrences
        .push(placed.clone());
    ir.model.occurrences.push(crate::products::Occurrence::new(
        placed,
        id("definition", "part"),
        None,
    ));
    assert_eq!(error_messages(&ir), Vec::<String>::new());
    let mut expected = ir.model.product_definitions.clone();
    let lost = expected[owner].occurrences.remove(0);
    expected[owner].unstated = Some(Unstated::Members);
    let design = ir.design.clone();
    let (outcome, _) = run(&mut ir, seed("model", "occurrences", lost.as_str()));
    assert!(outcome.dropped.is_empty(), "{outcome:?}");
    assert_eq!(
        outcome.marked,
        BTreeSet::from([expected[owner].id.as_str().to_owned()])
    );
    assert_eq!(ir.model.product_definitions, expected);
    assert_eq!(ir.design, design);
    assert_eq!(error_messages(&ir), Vec::<String>::new());
}

/// A lost body takes its topology, and its definition and its scope keep
/// the rest and are marked: no feature, container or parameter goes.
#[test]
fn a_lost_body_marks_its_definition_and_its_scope() {
    let mut ir = crate::validate::design::fixture::document();
    let body = ir.geometry.bodies[0].id.as_str().to_owned();
    let before = ir.design.clone();
    run(&mut ir, seed("geometry", "bodies", &body));
    assert!(ir.geometry.regions.is_empty() && ir.geometry.edges.is_empty());
    assert!(ir.geometry.surfaces.is_empty() && ir.geometry.points.is_empty());
    assert_eq!(ir.design.features, before.features);
    assert_eq!(ir.design.containers, before.containers);
    assert_eq!(ir.design.configurations, before.configurations);
    let mut scope = before.scopes[0].clone();
    scope.current[0].bodies.clear();
    scope.unstated = Some(Unstated::Members);
    assert_eq!(ir.design.scopes, [scope]);
    assert!(ir
        .model
        .product_definitions
        .iter()
        .any(|definition| definition.unstated.is_some() && definition.bodies.is_empty()));
    assert_eq!(error_messages(&ir), Vec::<String>::new());
}

fn process_id<T>(kind: &str, key: &str) -> T
where
    T: TryFrom<String>,
    T::Error: std::fmt::Debug,
{
    T::try_from(format!("test:process:{kind}#{key}")).unwrap()
}

/// A setup and a program that list an operation lose that step and keep the
/// others when the operation is given up. The same mark drops an optional
/// machine from each.
#[test]
fn a_setup_and_a_program_lose_a_listed_record() {
    use crate::process::setup::{ProgramStep, Step};
    use crate::validate::process::fixture::document;

    let mill: crate::design::ids::OperationId = process_id("operation", "mill");
    let mut ir = document();
    ir.process.programs[0]
        .steps
        .push(ProgramStep::Operation(mill.clone()));
    ir.finalize();
    assert_eq!(error_messages(&ir), Vec::<String>::new());

    let outcome = lose(&mut ir, &seed("process", "operations", mill.as_str()));
    assert!(
        !ir.process
            .operations
            .iter()
            .any(|operation| operation.id.as_str() == mill.as_str()),
        "{outcome:?}"
    );
    assert_eq!(
        outcome.marked,
        BTreeSet::from([
            process_id::<String>("setup", "1"),
            process_id::<String>("program", "1"),
        ])
    );
    let setup = &ir.process.setups[0];
    assert_eq!(setup.unstated, Some(Unstated::Members));
    assert_eq!(
        setup.steps,
        vec![Step::Folder {
            name: Some("holes".to_owned()),
            steps: vec![Step::Operation(process_id("operation", "dogbone"))],
        }]
    );
    let program = &ir.process.programs[0];
    assert_eq!(program.unstated, Some(Unstated::Members));
    assert_eq!(
        program.steps,
        vec![ProgramStep::Setup(process_id("setup", "1"))]
    );
    assert_eq!(error_messages(&ir), Vec::<String>::new());

    let mut ir = document();
    let machine: String = process_id("machine", "1");
    let outcome = lose(&mut ir, &seed("process", "machines", &machine));
    assert_eq!(
        outcome.marked,
        BTreeSet::from([
            process_id::<String>("setup", "1"),
            process_id::<String>("program", "1"),
        ])
    );
    assert!(ir.process.machines.is_empty());
    assert_eq!(ir.process.setups[0].machine, None);
    assert_eq!(ir.process.setups[0].unstated, Some(Unstated::Members));
    assert_eq!(ir.process.programs[0].machine, None);
    assert_eq!(ir.process.programs[0].unstated, Some(Unstated::Members));
    assert_eq!(error_messages(&ir), Vec::<String>::new());
}

/// A preset that loses its tool keeps its technology, and so does each
/// operation that uses the preset.
#[test]
fn a_preset_loses_its_tool() {
    use crate::process::technology::JetCut;
    use crate::process::tool::ToolClass;
    use crate::validate::process::fixture::document;

    let tool: String = process_id("tool", "1");
    let mut ir = document();
    ir.process.tools[0].class = ToolClass::JetCutter;
    let jet = crate::process::Choice {
        value: Some(JetCut::Through),
        parameters: BTreeSet::new(),
    };
    ir.process.presets[0].technology.jet_cut = Some(jet.clone());
    ir.process.operations[2].technology.jet_cut = Some(jet);
    assert_eq!(error_messages(&ir), Vec::<String>::new());
    let mill = ir.process.operations[2].clone();
    let mut preset = ir.process.presets[0].clone();

    let outcome = lose(&mut ir, &seed("process", "tools", &tool));
    assert!(outcome.marked.contains(preset.id.as_str()), "{outcome:?}");
    preset.tool = None;
    preset.unstated = Some(Unstated::Members);
    assert_eq!(ir.process.presets, [preset]);
    assert!(ir.process.operations.contains(&mill));
    assert_eq!(error_messages(&ir), Vec::<String>::new());
}

/// A step that binds a lost parameter goes, and its setup and its program
/// keep the others.
#[test]
fn a_step_that_binds_a_lost_parameter_goes() {
    use crate::design::dimension::{Dimension, ParamRef};
    use crate::process::groups::ProcessOwner;
    use crate::process::setup::{FunctionStep, NcFunction, ProgramStep, Step};
    use crate::validate::process::fixture::document;

    let held = document();
    let active: crate::design::ids::ProcessParameterId = process_id("parameter", "active");
    let stop = FunctionStep {
        function: NcFunction::Stop,
        suppressed: Some(Dimension::Negated(ParamRef::Process(active.clone()))),
        native_ref: None,
    };
    let mut ir = held.clone();
    ir.process.setups[0]
        .steps
        .push(Step::Function(stop.clone()));
    ir.process.programs[0]
        .steps
        .push(ProgramStep::Function(stop));
    let mut record = held.process.parameters[0].clone();
    record.id = active.clone();
    record.owner = ProcessOwner::Setup(process_id("setup", "1"));
    record.kind = Some(crate::design::units::ValueKind::Boolean);
    record.value = Some(crate::design::parameter::ParameterValue::Boolean(true));
    ir.process.parameters.push(record);
    ir.finalize();
    assert_eq!(error_messages(&ir), Vec::<String>::new());

    let outcome = lose(&mut ir, &seed("process", "parameters", active.as_str()));
    assert!(outcome.dropped.is_empty(), "{outcome:?}");
    assert_eq!(
        outcome.marked,
        BTreeSet::from([
            process_id::<String>("setup", "1"),
            process_id::<String>("program", "1"),
        ])
    );
    assert_eq!(ir.process.setups[0].steps, held.process.setups[0].steps);
    assert_eq!(ir.process.setups[0].unstated, Some(Unstated::Members));
    assert_eq!(ir.process.programs[0].steps, held.process.programs[0].steps);
    assert_eq!(ir.process.programs[0].unstated, Some(Unstated::Members));
    assert_eq!(error_messages(&ir), Vec::<String>::new());
}
