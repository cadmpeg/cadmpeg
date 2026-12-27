// SPDX-License-Identifier: Apache-2.0
//! Contract tests for the edit helpers.

use super::*;
use crate::design::selection::{PickResolution, UnresolvedPick, UnresolvedPickReason};
use crate::report::Severity;

#[test]
fn dimension_replaces_the_base_expression_and_refreshes_dependents() {
    let mut document = timeline();
    document
        .set_dimension(
            &parameter_id(1),
            Literal::Number {
                value: real(4.0),
                unit: mm(),
            },
        )
        .unwrap();
    assert_eq!(cache(&document, 1), Some(ParameterValue::Number(real(4.0))));
    assert_eq!(cache(&document, 2), Some(ParameterValue::Number(real(8.0))));
}

#[test]
fn expression_replacement_refreshes_dependent_values() {
    let mut document = timeline();
    document
        .set_parameter_expression(&parameter_id(1), neutral("3[mm]", &[], &[]))
        .unwrap();
    assert_eq!(cache(&document, 1), Some(ParameterValue::Number(real(3.0))));
    assert_eq!(cache(&document, 2), Some(ParameterValue::Number(real(6.0))));
}

#[test]
fn feature_replacement_marks_its_state_stale() {
    let mut document = timeline();
    document.design.evaluations[1].status = EvaluationStatus::Current;
    document
        .set_feature_definition(&feature(2), unresolved(2).definition)
        .unwrap();
    assert_eq!(status(&document, 2), EvaluationStatus::Stale);
}

#[test]
fn insertion_places_the_member_and_owned_parameter() {
    let mut document = timeline();
    document
        .insert_member(&id("container", 1), 1, owning(4, 40))
        .unwrap();
    let Container::Ordered { members, .. } = &document.design.containers[0] else {
        panic!("ordered container");
    };
    assert_eq!(members[1], Member::Feature(feature(4)));
    assert_eq!(
        document.design_parameter(&parameter_id(40)).unwrap().owner,
        Some(ParameterOwner::Feature(feature(4)))
    );
}

#[test]
fn removal_deletes_the_member_and_its_owned_parameter() {
    let mut document = timeline();
    document
        .insert_member(&id("container", 1), 1, owning(4, 40))
        .unwrap();
    document
        .remove_member(&Member::Feature(feature(4)))
        .unwrap();
    assert!(matches!(
        document.design_feature(&feature(4)),
        Err(EditError::UnknownFeature(_))
    ));
    assert!(matches!(
        document.design_parameter(&parameter_id(40)),
        Err(EditError::UnknownParameter(_))
    ));
}

#[test]
fn removal_clears_only_pick_caches_that_name_deleted_geometry() {
    let mut document = grouped();
    document.model.product_definitions[0].storage = crate::products::Storage::File {
        document: crate::products::ExternalDocument::default(),
        source: None,
    };
    let body = |key| EntityRef::Body(id("body", key));
    let pick = |name, resolved, resolution| Picked {
        target: PickTarget::Native { within: None },
        context: None,
        native: native_name(name).native,
        domain: None,
        witness: None,
        resolved,
        resolution,
    };
    let unresolved = |candidates| {
        Some(PickResolution::Unresolved(UnresolvedPick {
            reason: UnresolvedPickReason::MultipleCandidates,
            candidates,
        }))
    };
    let volume = |deleted: bool| {
        let removed = (!deleted).then(|| vec![body(2)]);
        let picks = vec![
            pick("original", removed.clone(), None),
            pick(
                "alias",
                removed,
                (!deleted).then_some(PickResolution::Alias),
            ),
            pick(
                "ambiguous",
                None,
                unresolved((!deleted).then(|| vec![body(1), body(2)])),
            ),
            pick("kept", Some(vec![body(1)]), None),
            pick(
                "kept alias",
                Some(vec![body(1)]),
                Some(PickResolution::Alias),
            ),
            pick(
                "kept candidates",
                None,
                unresolved(Some(vec![body(1), body(3)])),
            ),
        ];
        let measure = Measure {
            kind: MeasureKind::Volume,
            of: MeasureTarget::Selection(Selection {
                at: Anchor::Current,
                picks: Picks::Named(Members::new(picks).unwrap()),
                native: None,
            }),
            cached: None,
        };
        ParameterDefinition::Expression(neutral("@0", &[], &[measure]))
    };
    document.design.parameters.push(parameter(
        3,
        ValueKind::Quantity(Quantity::of(3, 0, 0, 0)),
        volume(false),
        None,
    ));
    let validate = |document: &CadIr| {
        let report = crate::validate::validate_neutral(document).unwrap();
        assert!(
            report
                .findings
                .iter()
                .all(|finding| finding.severity < Severity::Error),
            "{:?}",
            report.findings
        );
    };
    validate(&document);
    document
        .edit(&crate::report::strictness::Strictness::default())
        .unwrap()
        .remove_member(&Member::Feature(feature(2)))
        .unwrap();
    assert_eq!(document.design.parameters[0].definition, volume(true));
    validate(&document);
}
