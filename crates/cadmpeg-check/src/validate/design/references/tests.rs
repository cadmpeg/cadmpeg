// SPDX-License-Identifier: Apache-2.0

use cadmpeg_core::text::NonBlankString;

use cadmpeg_ir::test_support::design::{document, id, parameter};

use super::super::fixture::{arrangement, assert_no_design_finding, design_findings};
use cadmpeg_ir::design::configuration::AppearancePrecedence;
use cadmpeg_ir::design::configuration::{
    ArrangementAppearance, ArrangementKind, FeatureStateOverride, InstanceAppearance,
    MaterialOverride, MaterialRef, Publication,
};
use cadmpeg_ir::design::container::Container;
use cadmpeg_ir::design::feature::{Driver, FeatureOperation};
use cadmpeg_ir::design::ops::surface::{MeshFeature, MeshKind};
use cadmpeg_ir::design::parameter::{ParameterDefinition, ParameterOwner};
use cadmpeg_ir::design::refs::Member;
use cadmpeg_ir::design::selection::{Anchor, OccurrencePath, Picks, Selection};
use cadmpeg_ir::design::units::{Quantity, ValueKind};
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::report::Severity;

#[track_caller]
fn assert_dangling(change: impl FnOnce(&mut CadIr), record: &str, target: &str) {
    let mut ir = document();
    change(&mut ir);
    let found: Vec<_> = design_findings(&ir)
        .into_iter()
        .filter(|finding| {
            finding.severity == Severity::Error
                && finding.entity.as_deref() == Some(record)
                && finding.message.contains(target)
        })
        .collect();
    assert_eq!(found.len(), 1, "{found:#?}");
}

#[test]
fn a_record_that_names_a_missing_record_is_an_error() {
    assert_no_design_finding(&document());

    let extrude = "test:design:feature#extrude";
    assert_dangling(
        |ir| ir.design.features[0].component = Some(id("definition", "missing")),
        extrude,
        "test:design:definition#missing",
    );
    assert_dangling(
        |ir| ir.design.features[0].driven_by = Some(Driver::Feature(id("feature", "missing"))),
        extrude,
        "test:design:feature#missing",
    );
    assert_dangling(
        |ir| {
            ir.design.features[0].definition.operation =
                FeatureOperation::Mesh(Box::new(MeshFeature::new(
                    Selection::new(Anchor::Input, Picks::Unread),
                    MeshKind::Section {
                        sketch: id("sketch", "missing"),
                    },
                )));
        },
        extrude,
        "test:design:sketch#missing",
    );
    assert_dangling(
        |ir| {
            let Container::Ordered { members, .. } = &mut ir.design.containers[0] else {
                panic!("unexpected branch")
            };
            members.push(Member::Feature(id("feature", "missing")));
        },
        "test:design:container#timeline",
        "test:design:feature#missing",
    );
    assert_dangling(
        |ir| ir.design.scopes[0].definition = id("definition", "missing"),
        "test:design:definition#missing",
        "names product definition test:design:definition#missing",
    );
    assert_dangling(
        |ir| {
            ir.design.scopes[0].active_configuration = Some(id("configuration", "missing"));
        },
        "test:design:definition#part",
        "test:design:configuration#missing",
    );
}

#[test]
fn a_parameter_names_records_of_the_document() {
    let owned = |owner| {
        let mut parameter = parameter("size", ValueKind::Integer);
        parameter.owner = Some(owner);
        parameter
    };
    let size = "test:design:parameter#size";
    assert_dangling(
        |ir| {
            ir.design
                .parameters
                .push(owned(ParameterOwner::Feature(id("feature", "missing"))));
        },
        size,
        "test:design:feature#missing",
    );
    assert_dangling(
        |ir| {
            ir.design
                .parameters
                .push(owned(ParameterOwner::Container(id("container", "missing"))));
        },
        size,
        "test:design:container#missing",
    );
    assert_dangling(
        |ir| {
            let mut parameter = parameter("size", ValueKind::Integer);
            parameter.definition = ParameterDefinition::Assigned(id("program", "missing"));
            ir.design.parameters.push(parameter);
        },
        size,
        "test:design:program#missing",
    );
    assert_dangling(
        |ir| {
            let mut parameter = parameter("size", ValueKind::Integer);
            parameter.scope = id("definition", "missing");
            ir.design.parameters.push(parameter);
        },
        size,
        "test:design:definition#missing",
    );
}

#[test]
fn a_configuration_and_an_arrangement_name_records_of_the_document() {
    let base = "test:design:configuration#base";
    assert_dangling(
        |ir| {
            ir.design.configurations[0].overrides.features.insert(
                id("feature", "missing"),
                FeatureStateOverride {
                    suppressed: Some(true),
                    ..FeatureStateOverride::new()
                },
            );
        },
        base,
        "test:design:feature#missing",
    );
    assert_dangling(
        |ir| {
            ir.design.configurations[0]
                .materials
                .push(MaterialOverride::new(MaterialRef::Material(id(
                    "material", "missing",
                ))));
        },
        base,
        "test:design:material#missing",
    );
    assert_dangling(
        |ir| {
            let mut display = arrangement("shown", ArrangementKind::Display);
            display.appearances.push(ArrangementAppearance {
                appearance: Some(InstanceAppearance {
                    appearance: id("appearance", "missing"),
                    precedence: AppearancePrecedence::Outer,
                }),
                ..ArrangementAppearance::new(OccurrencePath(Vec::new()))
            });
            ir.design.arrangements.push(display);
        },
        "test:design:arrangement#shown",
        "test:design:appearance#missing",
    );
}

#[test]
fn a_publication_names_a_design_scope() {
    assert_dangling(
        |ir| {
            ir.design.publications.push(Publication::new(
                id("publication", "face"),
                id("definition", "missing"),
                NonBlankString::new("face").unwrap(),
            ));
        },
        "test:design:publication#face",
        "test:design:definition#missing",
    );
}

#[test]
fn a_duplicate_increment_error_does_not_suppress_dangling_reference() {
    use cadmpeg_ir::design::dimension::Dimension;
    use cadmpeg_ir::design::ops::body::{Pattern, PatternInstances, PatternSeeds};
    use cadmpeg_ir::design::ops::shared::{
        Increment, LinearLayout, LinearRun, PatternLayout, PatternRun, Spacing,
    };
    use cadmpeg_ir::design::selection::Picks;
    let mut ir = document();
    let missing: cadmpeg_ir::design::ids::ParameterId = id("parameter", "missing");
    let run = PatternRun {
        increments: vec![
            Increment::new(missing.clone()),
            Increment::new(missing.clone()),
        ],
        ..PatternRun::new(
            Spacing::Pitch {
                count: Some(Dimension::Literal(2)),
                pitch: Some(Dimension::Literal(
                    cadmpeg_ir::scalar::Length::new(1.0).unwrap(),
                )),
            },
            None,
        )
    };
    let pattern = Pattern::new(
        PatternSeeds::Features {
            features: Selection::new(Anchor::Input, Picks::Unread),
            method: None,
        },
        PatternLayout::Linear(LinearLayout::new(LinearRun {
            direction: cadmpeg_ir::test_support::unsolved_construction(),
            run,
        })),
        PatternInstances::Implicit(Vec::new()),
    );
    ir.design.features[0].definition.operation = FeatureOperation::Pattern(Box::new(pattern));
    let found = design_findings(&ir);
    assert!(
        found
            .iter()
            .any(|f| f.rule.as_str() == "design.increment-parameter-appears-twice-one-run"),
        "{found:#?}"
    );
    assert!(
        found.iter().any(|f| {
            f.rule.as_str() == "design.reference-names-no-record"
                && f.message.contains("test:design:parameter#missing")
        }),
        "dangling reference was suppressed by unrelated error message: {found:#?}"
    );
}

/// The records that `design.reference-names-no-record` reports for the first
/// parameter, read from the text that prints them.
fn dangling_records_of_the_first_parameter(ir: &CadIr) -> Vec<String> {
    let owner = ir.design.parameters[0].id.as_str();
    design_findings(ir)
        .into_iter()
        .filter(|finding| {
            finding.rule.as_str() == "design.reference-names-no-record"
                && finding.entity.as_deref() == Some(owner)
        })
        .map(|finding| finding.message)
        .collect()
}

#[test]
fn an_owner_that_a_rule_reports_missing_is_reported_once() {
    let mut ir = document();
    ir.design
        .parameters
        .push(parameter("width", ValueKind::Quantity(Quantity::LENGTH)));
    ir.design.parameters[0].owner = Some(ParameterOwner::Feature(id("feature", "missing")));
    assert_eq!(
        dangling_records_of_the_first_parameter(&ir),
        Vec::<String>::new()
    );
}

#[test]
fn a_missing_scope_is_reported_beside_an_owner_outside_that_scope() {
    let mut ir = document();
    ir.design
        .parameters
        .push(parameter("width", ValueKind::Quantity(Quantity::LENGTH)));
    ir.design.parameters[0].owner = Some(ParameterOwner::Feature(id("feature", "extrude")));
    ir.design.parameters[0].scope = id("definition", "missing");
    let found = design_findings(&ir);
    assert!(
        found
            .iter()
            .any(|finding| finding.rule.as_str() == "design.parameter-owner-no-feature-scope"),
        "{found:#?}"
    );
    assert_eq!(dangling_records_of_the_first_parameter(&ir).len(), 1);
}
