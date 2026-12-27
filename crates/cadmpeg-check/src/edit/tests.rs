// SPDX-License-Identifier: Apache-2.0
//! The resolvers and edit helpers on small documents.

use super::Editor;
use cadmpeg_core::json;
use cadmpeg_core::serde_erase::json;
use cadmpeg_core::text::NonBlankString;
use cadmpeg_ir::changes::Literal;
use cadmpeg_ir::design::configuration::{
    ArrangementRef, DesignConfiguration, FeatureStateOverride, Overrides, ParameterOverride,
};
use cadmpeg_ir::design::construction::{
    Construction, ConstructionInput, InputRole, Relation, Subject,
};
use cadmpeg_ir::design::container::{Container, OrderedKind, Rollback};
use cadmpeg_ir::design::evaluation::{
    CurrentState, EvaluationStatus, StateBase, StateContent, StateDelta,
};
use cadmpeg_ir::design::expr::{
    Expression, ExpressionDialect, ExpressionToken, Measure, MeasureKind, MeasureTarget, Neutral,
};
use cadmpeg_ir::design::feature::{Feature, FeatureDefinition, FeatureOperation};
use cadmpeg_ir::design::names::{NameEntry, NameKind, TopoName};
use cadmpeg_ir::design::ops::datum::{Datum, DatumElement};
use cadmpeg_ir::design::options::NativeOptions;
use cadmpeg_ir::design::parameter::{
    DesignParameter, Deviations, FitDeviations, ParameterDefinition, ParameterOwner,
    ParameterValue, Tolerance,
};
use cadmpeg_ir::design::refs::{ConfigurationRef, EntityRef, Evaluated, Member, Position};
use cadmpeg_ir::design::scope::{DesignScope, OccurrenceDesign};
use cadmpeg_ir::design::selection::{Anchor, Members, PickTarget, Picked, Picks, Selection};
use cadmpeg_ir::design::units::{Quantity, Unit, UnitSymbol, ValueKind};
use cadmpeg_ir::ids::{BodyId, OccurrenceId, ProductDefinitionId};
use cadmpeg_ir::pmi::LimitsAndFits;
use cadmpeg_ir::queries::EditError;
use cadmpeg_ir::queries::ParameterDrivers;
use cadmpeg_ir::scalar::FiniteReal;
use cadmpeg_ir::test_support::changes::{
    after, arrangement, body, cache, configuration, configured, definition, evaluation, feature,
    grouped, id, length, length_override, measure, mm, native_name, neutral, operation, owning,
    parameter, parameter_id, product_definition, real, reference, rolled_back, status, timeline,
    unresolved, with_base, with_bodies,
};
use cadmpeg_ir::units::FinitePoint3;
use cadmpeg_ir::CadIr;
use std::collections::{BTreeMap, BTreeSet};

#[test]
fn set_dimension_refuses_a_driven_parameter() {
    let mut document = timeline();
    let refused = Editor::new(
        &mut document,
        &cadmpeg_ir::report::strictness::Strictness::default(),
    )
    .unwrap()
    .set_dimension(
        &parameter_id(2),
        Literal::Number {
            value: real(5.0),
            unit: mm(),
        },
    );
    assert_eq!(
        refused,
        Err(EditError::DrivenParameter {
            parameter: parameter_id(2),
            drivers: ParameterDrivers::References(vec![reference(1)]),
        })
    );
    document.design.parameters[1].definition = ParameterDefinition::Driven;
    assert!(matches!(
        Editor::new(
            &mut document,
            &cadmpeg_ir::report::strictness::Strictness::default()
        )
        .unwrap()
        .set_dimension(&parameter_id(2), Literal::Boolean(true)),
        Err(EditError::DrivenParameter {
            drivers: ParameterDrivers::Geometry,
            ..
        })
    ));
    assert!(matches!(
        Editor::new(
            &mut document,
            &cadmpeg_ir::report::strictness::Strictness::default()
        )
        .unwrap()
        .set_dimension(&parameter_id(1), Literal::Boolean(true)),
        Err(EditError::KindMismatch { .. })
    ));
}

fn errors_only(findings: &[cadmpeg_ir::report::check::Finding]) -> bool {
    !findings.is_empty()
        && findings
            .iter()
            .all(|finding| finding.severity == cadmpeg_ir::report::Severity::Error)
}

#[test]
fn an_edit_whose_result_holds_an_error_is_refused() {
    let mut document = timeline();
    let before = document.clone();
    let stateless = operation(2, FeatureOperation::Spreadsheet(id("spreadsheet", 2))).definition;
    match Editor::new(
        &mut document,
        &cadmpeg_ir::report::strictness::Strictness::default(),
    )
    .unwrap()
    .set_feature_definition(&feature(2), stateless)
    {
        Err(EditError::Invalid(findings)) => assert!(errors_only(&findings), "{findings:?}"),
        other => panic!("a stateless feature with evaluations is an Error: {other:?}"),
    }
    assert_eq!(document, before, "a refused edit changes nothing");
}

#[test]
fn set_dimension_refuses_a_bare_number_on_a_length() {
    let mut document = timeline();
    let result = Editor::new(
        &mut document,
        &cadmpeg_ir::report::strictness::Strictness::default(),
    )
    .unwrap()
    .set_dimension(
        &parameter_id(1),
        Literal::Number {
            value: FiniteReal::new(20.0).unwrap(),
            unit: Unit::default(),
        },
    );
    assert!(
        matches!(result, Err(EditError::KindMismatch { .. })),
        "{result:?}"
    );
}

fn counted(document: &mut CadIr) {
    document.design.parameters.push(parameter(
        7,
        ValueKind::Integer,
        ParameterDefinition::Expression(neutral("3", &[], &[])),
        Some(ParameterValue::Integer(3)),
    ));
}

#[test]
fn set_dimension_takes_a_whole_number_with_no_unit_for_an_integer() {
    let mut document = timeline();
    counted(&mut document);
    let before = document.clone();
    let number = |value: f64, unit: Unit| Literal::Number {
        value: real(value),
        unit,
    };
    for refused in [number(2.5, Unit(Vec::new())), number(2.0, mm())] {
        let result = Editor::new(
            &mut document,
            &cadmpeg_ir::report::strictness::Strictness::default(),
        )
        .unwrap()
        .set_dimension(&parameter_id(7), refused.clone());
        assert!(
            matches!(result, Err(EditError::KindMismatch { .. })),
            "{refused:?}: {result:?}"
        );
        assert_eq!(document, before, "refusing {refused:?} changes nothing");
    }
    Editor::new(
        &mut document,
        &cadmpeg_ir::report::strictness::Strictness::default(),
    )
    .unwrap()
    .set_dimension(&parameter_id(7), number(4.0, Unit(Vec::new())))
    .unwrap();
    assert_eq!(cache(&document, 7), Some(ParameterValue::Integer(4)));
}

#[test]
fn an_integer_expression_whose_value_is_not_whole_has_no_cache() {
    let mut document = timeline();
    counted(&mut document);
    Editor::new(
        &mut document,
        &cadmpeg_ir::report::strictness::Strictness::default(),
    )
    .unwrap()
    .set_parameter_expression(&parameter_id(7), neutral("5 / 2", &[], &[]))
    .unwrap();
    assert_eq!(cache(&document, 7), None, "the rule is a Warning");
}

#[test]
fn an_edit_clears_the_resolved_transformation_its_parameter_binds() {
    let mut document = timeline();
    let identity = json::to_value(cadmpeg_ir::transform::Transform::identity()).unwrap();
    let moved = |parameter: u32| -> FeatureOperation {
        json::from_value(json!({
            "kind": "transform_bodies",
            "value": {
                "bodies": {"at": {"kind": "input"}, "picks": {"kind": "unread"}},
                "transformation": {
                    "steps": [{"kind": "components", "value": {"delta": [
                        {"kind": "parameter", "value": parameter_id(parameter).as_str()},
                        {"kind": "literal", "value": 0.0},
                        {"kind": "literal", "value": 0.0},
                    ]}}],
                    "resolved": identity,
                },
                "native_options": {},
                "source_settings": {},
            },
        }))
        .unwrap()
    };
    document.design.features[2] = operation(3, moved(1));
    document
        .design
        .evaluations
        .retain(|evaluation| evaluation.of != Evaluated::Tool(feature(3)));
    Editor::new(
        &mut document,
        &cadmpeg_ir::report::strictness::Strictness::default(),
    )
    .unwrap()
    .set_dimension(
        &parameter_id(1),
        Literal::Number {
            value: real(4.0),
            unit: mm(),
        },
    )
    .unwrap();
    let FeatureOperation::TransformBodies(transform) =
        &document.design.features[2].definition.operation
    else {
        panic!("a transform");
    };
    assert_eq!(transform.transformation.resolved, None);
}

fn with_an_unstated_container() -> CadIr {
    let mut document = timeline();
    let Container::Ordered { id, members, .. } = &document.design.containers[0] else {
        panic!("ordered");
    };
    document.design.containers[0] = Container::Unstated {
        id: id.clone(),
        members: members.iter().cloned().collect(),
    };
    document
}

#[test]
fn an_edit_that_needs_an_unstated_order_refuses() {
    let mut document = with_an_unstated_container();
    let before = document.clone();
    let unknown = Err(EditError::Unstated(
        id::<cadmpeg_ir::design::ids::ContainerId>("container", 1)
            .as_str()
            .to_owned(),
    ));
    let mut editor = Editor::new(
        &mut document,
        &cadmpeg_ir::report::strictness::Strictness::default(),
    )
    .unwrap();
    assert_eq!(
        editor.insert_member(&id("container", 1), 1, owning(4, 40)),
        unknown
    );
    assert_eq!(editor.remove_member(&Member::Feature(feature(2))), unknown);
    assert_eq!(document, before);
}

#[test]
fn set_dimension_marks_dependents_and_recomputes_caches() {
    let mut document = timeline();
    document.design.parameters.push(DesignParameter {
        owner: Some(ParameterOwner::Feature(feature(3))),
        ..length(
            3,
            neutral("@0 * 2", &[], &[measure(after(2), 4.0)]),
            Some(8.0),
        )
    });
    document.design.parameters.push(length(
        4,
        neutral("@0 + $0", &[reference(1)], &[measure(after(1), 1.0)]),
        Some(11.0),
    ));
    document.design.parameters[1].tolerance = Some(Tolerance::Fit {
        fit: json::from_value::<LimitsAndFits>(json!({
            "form_variance": "H", "zone": "shaft", "grade": "7", "source": {"kind": "iso286"}
        }))
        .unwrap(),
        mate: None,
        deviations: Some(FitDeviations::Cell(Deviations {
            lower: real(-0.01),
            upper: real(0.0),
        })),
    });
    document.design.configurations.push(DesignConfiguration {
        id: configuration(1),
        scope: definition(),
        name: NonBlankString::new("Other".to_owned()),
        position: None,
        parent: None,
        comment: None,
        overrides: Overrides {
            parameters: BTreeMap::from([
                (
                    parameter_id(1),
                    ParameterOverride {
                        expression: None,
                        value: Some(ParameterValue::Number(real(12.0))),
                    },
                ),
                (
                    parameter_id(2),
                    ParameterOverride {
                        expression: Some(neutral("$0 * 3", &[reference(1)], &[])),
                        value: Some(ParameterValue::Number(real(36.0))),
                    },
                ),
            ]),
            ..Overrides::default()
        },
        active_arrangements: BTreeSet::new(),
        materials: Vec::new(),
        native_ref: None,
        unstated: None,
    });
    with_base(&mut document);

    Editor::new(
        &mut document,
        &cadmpeg_ir::report::strictness::Strictness::default(),
    )
    .unwrap()
    .set_dimension(
        &parameter_id(1),
        Literal::Number {
            value: real(2.0),
            unit: Unit::from(UnitSymbol::Cm),
        },
    )
    .unwrap();

    assert_eq!(
        cache(&document, 1),
        Some(ParameterValue::Number(real(20.0)))
    );
    assert_eq!(
        cache(&document, 2),
        Some(ParameterValue::Number(real(40.0)))
    );
    assert_eq!(
        cache(&document, 3),
        None,
        "its measure reads a state after the edit"
    );
    assert_eq!(
        cache(&document, 4),
        Some(ParameterValue::Number(real(21.0)))
    );
    let measured = |key: u32| match &document
        .design_parameter(&parameter_id(key))
        .unwrap()
        .definition
    {
        ParameterDefinition::Expression(Expression::Neutral(Neutral(node))) => {
            cadmpeg_ir::design::expr::print(node).unwrap().measures[0].cached
        }
        other => panic!("{other:?}"),
    };
    assert_eq!(measured(3), None);
    assert_eq!(measured(4), Some(real(1.0)));
    assert!(matches!(
        &document.design.parameters[1].tolerance,
        Some(Tolerance::Fit {
            deviations: None,
            ..
        })
    ));
    let overrides = &document.design.configurations[0].overrides.parameters;
    assert!(
        !overrides.contains_key(&parameter_id(1)),
        "a value-only override of the edit states nothing"
    );
    assert_eq!(
        overrides[&parameter_id(2)].value,
        Some(ParameterValue::Number(real(60.0)))
    );

    assert_eq!(status(&document, 1), EvaluationStatus::Failed);
    assert_eq!(status(&document, 2), EvaluationStatus::Stale);
    assert_eq!(status(&document, 3), EvaluationStatus::Stale);
    assert_eq!(
        document.design.scopes[0].current[0].status,
        EvaluationStatus::Stale
    );
}

#[test]
fn set_feature_definition_marks_the_states_after_the_feature() {
    let mut document = timeline();
    document
        .design
        .features
        .iter_mut()
        .find(|record| record.id == feature(2))
        .unwrap()
        .unstated = Some(cadmpeg_ir::topology::Unstated::Members);
    for evaluation in &mut document.design.evaluations {
        evaluation.status = EvaluationStatus::Current;
        evaluation.content.get_or_insert_with(|| with_bodies(&[]));
    }
    Editor::new(
        &mut document,
        &cadmpeg_ir::report::strictness::Strictness::default(),
    )
    .unwrap()
    .set_feature_definition(&feature(2), unresolved(2).definition)
    .unwrap();
    assert!(document
        .design
        .features
        .iter()
        .find(|record| record.id == feature(2))
        .unwrap()
        .unstated
        .is_none());
    assert_eq!(status(&document, 1), EvaluationStatus::Current);
    assert_eq!(status(&document, 2), EvaluationStatus::Stale);
    assert_eq!(status(&document, 3), EvaluationStatus::Stale);
    assert_eq!(
        document.design.scopes[0].current[0].status,
        EvaluationStatus::Stale
    );
    for evaluation in &mut document.design.evaluations {
        evaluation.status = EvaluationStatus::Current;
    }
    let replacement = unresolved(2).definition;
    Editor::new(
        &mut document,
        &cadmpeg_ir::report::strictness::Strictness::default(),
    )
    .unwrap()
    .set_feature_definition(&feature(3), replacement)
    .unwrap();
    assert_eq!(status(&document, 1), EvaluationStatus::Stale);
    assert_eq!(status(&document, 2), EvaluationStatus::Current);
    assert_eq!(status(&document, 3), EvaluationStatus::Current);
    assert_eq!(
        cache(&document, 2),
        Some(ParameterValue::Number(real(20.0)))
    );
}

#[test]
fn an_occurrence_value_resolves_through_the_arrangement_in_force() {
    let mut document = timeline();
    document.design.arrangements = vec![
        arrangement(
            1,
            BTreeMap::from([(parameter_id(1), length_override("5[mm]", &[], 5.0))]),
        ),
        arrangement(2, BTreeMap::new()),
    ];
    document.design.scopes[0].active_arrangements = BTreeSet::from([id("arrangement", 1)]);
    document.design.configurations.push(DesignConfiguration {
        id: configuration(1),
        scope: definition(),
        name: NonBlankString::new("Seven".to_owned()),
        position: None,
        parent: None,
        comment: None,
        overrides: Overrides {
            parameters: BTreeMap::from([(parameter_id(1), length_override("7[mm]", &[], 7.0))]),
            ..Overrides::default()
        },
        active_arrangements: BTreeSet::new(),
        materials: Vec::new(),
        native_ref: None,
        unstated: None,
    });
    with_base(&mut document);
    let doubled = BTreeMap::from([(
        parameter_id(2),
        length_override("$0 * 2", &[reference(1)], 1.0),
    )]);
    let occurrence = |key: u32| -> OccurrenceId { id("occurrence", key) };
    let assembly: ProductDefinitionId = id("product-definition", 2);
    document.model.product_definitions = vec![product_definition(&[]), {
        let mut placing = cadmpeg_ir::products::ProductDefinition::new(
            assembly.clone(),
            cadmpeg_ir::products::Storage::Embedded,
        );
        placing.kind = Some(cadmpeg_ir::products::ProductDefinitionKind::Assembly);
        placing.occurrences = vec![occurrence(1), occurrence(2)];
        placing
    }];
    document.model.occurrences = [1, 2]
        .into_iter()
        .map(|key| cadmpeg_ir::products::Occurrence::new(occurrence(key), definition(), None))
        .collect();
    document.design.scopes.push(DesignScope {
        definition: assembly,
        roots: Vec::new(),
        active_configuration: None,
        active_arrangements: BTreeSet::new(),
        occurrences: BTreeMap::new(),
        current: Vec::new(),
        unproduced: BTreeSet::new(),
        unstated: None,
    });
    document.design.scopes[1].occurrences = BTreeMap::from([
        (
            occurrence(1),
            OccurrenceDesign {
                configuration: None,
                arrangements: Vec::new(),
                grounded: None,
                flexible: None,
                parameters: doubled.clone(),
            },
        ),
        (
            occurrence(2),
            OccurrenceDesign {
                configuration: Some(ConfigurationRef::Local(configuration(1))),
                arrangements: vec![ArrangementRef::Local(id("arrangement", 2))],
                grounded: None,
                flexible: None,
                parameters: doubled,
            },
        ),
    ]);

    Editor::new(
        &mut document,
        &cadmpeg_ir::report::strictness::Strictness::default(),
    )
    .unwrap()
    .set_parameter_expression(&parameter_id(1), neutral("10[mm]", &[], &[]))
    .unwrap();

    let value = |key: u32| {
        document.design.scopes[1].occurrences[&occurrence(key)].parameters[&parameter_id(2)]
            .value
            .clone()
    };
    assert_eq!(
        value(1),
        Some(ParameterValue::Number(real(10.0))),
        "the base's positional arrangement sets p1 to 5"
    );
    assert_eq!(
        value(2),
        Some(ParameterValue::Number(real(14.0))),
        "the occurrence's configuration sets p1 to 7, and its own arrangement overrides nothing"
    );
}

#[test]
fn set_parameter_expression_refuses_an_ill_typed_tree() {
    let mut document = timeline();
    document.design.parameters[1].value = None;
    let before = json::to_value(&document.design).unwrap();
    for (text, refs) in [
        ("if(true, 2[mm], 1[deg])", &[][..]),
        ("if(false, 1[deg], 2[mm])", &[]),
        ("if(1, 2[mm], 3[mm])", &[]),
        ("min(1[mm])", &[]),
        ("max(1[mm])", &[]),
        ("atan2(1[mm]) * 1[mm] / 1[rad]", &[]),
        ("mod(1[mm])", &[]),
        ("$0 + 1[deg]", &[reference(2)][..]),
        ("t * 1[mm]", &[]),
        ("bendradius", &[]),
        ("\"a\"", &[]),
        ("$0", &[reference(9)][..]),
    ] {
        let refused = Editor::new(
            &mut document,
            &cadmpeg_ir::report::strictness::Strictness::default(),
        )
        .unwrap()
        .set_parameter_expression(&parameter_id(1), neutral(text, refs, &[]));
        assert!(refused.is_err(), "{text} is refused");
        assert_eq!(
            json::to_value(&document.design).unwrap(),
            before,
            "refusing {text} changes nothing"
        );
    }
    for text in [
        "if(true, 2[mm], 3[mm])",
        "min(1[mm], 2[cm])",
        "max(1[mm], 2[mm], 3[mm])",
    ] {
        Editor::new(
            &mut document,
            &cadmpeg_ir::report::strictness::Strictness::default(),
        )
        .unwrap()
        .set_parameter_expression(&parameter_id(1), neutral(text, &[], &[]))
        .unwrap();
    }
    assert_eq!(cache(&document, 1), Some(ParameterValue::Number(real(3.0))));
}

#[test]
fn set_parameter_expression_refuses_a_neutral_reference_to_a_native_kind() {
    let source = |tokens| Expression::Source {
        dialect: ExpressionDialect::Nx,
        tokens,
        unplaced: Vec::new(),
    };
    let mut document = timeline();
    document.design.parameters.push(parameter(
        5,
        ValueKind::Native(NonBlankString::new("nx:list").unwrap()),
        ParameterDefinition::Expression(source(vec![ExpressionToken::Text("{1, 2}".into())])),
        None,
    ));
    let mut unkinded = document.design.parameters.last().unwrap().clone();
    unkinded.id = parameter_id(6);
    unkinded.name = Some(NonBlankString::new("p6").unwrap());
    unkinded.kind = None;
    document.design.parameters.push(unkinded);
    let before = document.clone();
    for target in [5, 6] {
        for text in ["$0", "$0 + 1[mm]", "if(true, $0, 1[mm])"] {
            let refused = Editor::new(
                &mut document,
                &cadmpeg_ir::report::strictness::Strictness::default(),
            )
            .unwrap()
            .set_parameter_expression(&parameter_id(1), neutral(text, &[reference(target)], &[]));
            assert!(
                matches!(refused, Err(EditError::KindMismatch { .. })),
                "{text} is refused: {refused:?}"
            );
            assert_eq!(document, before, "refusing {text} changes nothing");
        }
    }
    let refused = Editor::new(
        &mut document,
        &cadmpeg_ir::report::strictness::Strictness::default(),
    )
    .unwrap()
    .set_parameter_expression(&parameter_id(6), neutral("2", &[], &[]));
    assert!(
        matches!(refused, Err(EditError::KindMismatch { .. })),
        "a parameter of no kind takes no neutral expression: {refused:?}"
    );
    Editor::new(
        &mut document,
        &cadmpeg_ir::report::strictness::Strictness::default(),
    )
    .unwrap()
    .set_parameter_expression(
        &parameter_id(5),
        source(vec![ExpressionToken::Text("{3, 4}".into())]),
    )
    .unwrap();
    Editor::new(
        &mut document,
        &cadmpeg_ir::report::strictness::Strictness::default(),
    )
    .unwrap()
    .set_parameter_expression(
        &parameter_id(1),
        source(vec![
            ExpressionToken::Text("size(".into()),
            ExpressionToken::Reference(reference(5)),
            ExpressionToken::Text(") * 1".into()),
        ]),
    )
    .unwrap();
}

#[test]
fn inserting_a_member_marks_later_states_and_moves_folders() {
    let mut document = timeline();
    for evaluation in &mut document.design.evaluations {
        evaluation.status = EvaluationStatus::Current;
        evaluation.content.get_or_insert_with(|| with_bodies(&[]));
    }
    Editor::new(
        &mut document,
        &cadmpeg_ir::report::strictness::Strictness::default(),
    )
    .unwrap()
    .insert_member(&id("container", 1), 1, owning(4, 40))
    .unwrap();
    let Container::Ordered {
        members, folders, ..
    } = &document.design.containers[0]
    else {
        panic!("ordered");
    };
    assert_eq!(members[1], Member::Feature(feature(4)));
    assert_eq!((folders[0].first, folders[0].last), (2, 3));
    assert!(document.design_feature(&feature(4)).is_ok());
    assert_eq!(
        document.design_parameter(&parameter_id(40)).unwrap().owner,
        Some(ParameterOwner::Feature(feature(4)))
    );
    assert_eq!(status(&document, 1), EvaluationStatus::Stale);
    assert_eq!(status(&document, 2), EvaluationStatus::Stale);
    assert_eq!(
        Editor::new(
            &mut document,
            &cadmpeg_ir::report::strictness::Strictness::default()
        )
        .unwrap()
        .insert_member(&id("container", 1), 0, owning(4, 41)),
        Err(EditError::DuplicateId(feature(4).as_str().to_owned()))
    );
    assert!(matches!(
        Editor::new(
            &mut document,
            &cadmpeg_ir::report::strictness::Strictness::default()
        )
        .unwrap()
        .insert_member(&id("container", 1), 9, owning(5, 50)),
        Err(EditError::IndexOutOfRange { index: 9, .. })
    ));
}

#[test]
fn insertion_takes_one_member_and_what_it_owns() {
    let mut document = timeline();
    let before = document.clone();
    let mut two = owning(4, 40);
    two.features.push(unresolved(5));
    assert!(matches!(
        Editor::new(
            &mut document,
            &cadmpeg_ir::report::strictness::Strictness::default()
        )
        .unwrap()
        .insert_member(&id("container", 1), 1, two),
        Err(EditError::NotOneMember(_))
    ));
    let mut stray = owning(4, 40);
    stray.parameters[0].owner = None;
    assert!(matches!(
        Editor::new(
            &mut document,
            &cadmpeg_ir::report::strictness::Strictness::default()
        )
        .unwrap()
        .insert_member(&id("container", 1), 1, stray),
        Err(EditError::NotOneMember(_))
    ));
    let mut with_configurations = owning(4, 40);
    with_configurations.configurations = configured().design.configurations;
    assert!(matches!(
        Editor::new(
            &mut document,
            &cadmpeg_ir::report::strictness::Strictness::default()
        )
        .unwrap()
        .insert_member(&id("container", 1), 1, with_configurations),
        Err(EditError::NotOneMember(_))
    ));
    let mut nested = owning(4, 40);
    nested.containers.push(Container::Ordered {
        name: None,
        id: id("container", 2),
        kind: OrderedKind::Body,
        members: vec![Member::Feature(feature(4))],
        folders: Vec::new(),
        rollback: Some(Rollback::End),
        placement: None,
    });
    assert_eq!(document, before, "a refused insertion changes nothing");
    Editor::new(
        &mut document,
        &cadmpeg_ir::report::strictness::Strictness::default(),
    )
    .unwrap()
    .insert_member(&id("container", 1), 1, nested)
    .unwrap();
    let Container::Ordered { members, .. } = &document.design.containers[0] else {
        panic!("ordered");
    };
    assert_eq!(members[1], Member::Container(id("container", 2)));
}

#[test]
fn removing_a_member_rebases_and_retargets() {
    let mut document = timeline();
    rolled_back(&mut document);
    let mut later = with_bodies(&[3]);
    later.base = StateBase::Evaluation(id("evaluation", 2));
    later.delta.removed = vec![cadmpeg_ir::design::refs::RecordRef::Body(id("body", 2))];
    document
        .design
        .evaluations
        .push(evaluation(4, Evaluated::State(after(3)), None, Some(later)));
    document.design.parameters.push(DesignParameter {
        owner: Some(ParameterOwner::Feature(feature(3))),
        ..length(3, neutral("@0", &[], &[measure(after(2), 4.0)]), Some(4.0))
    });
    document.design.parameters.push(DesignParameter {
        owner: Some(ParameterOwner::Feature(feature(2))),
        ..length(5, neutral("3[mm]", &[], &[]), Some(3.0))
    });
    document.design.configurations.push(DesignConfiguration {
        id: configuration(1),
        scope: definition(),
        name: NonBlankString::new("Only".to_owned()),
        position: None,
        parent: None,
        comment: None,
        overrides: Overrides {
            parameters: BTreeMap::from([(parameter_id(5), length_override("4[mm]", &[], 4.0))]),
            features: BTreeMap::from([(
                feature(2),
                FeatureStateOverride {
                    suppressed: None,
                    definition: Some(unresolved(2).definition),
                },
            )]),
            ..Overrides::default()
        },
        active_arrangements: BTreeSet::new(),
        materials: Vec::new(),
        native_ref: None,
        unstated: None,
    });
    document.design.scopes[0].active_configuration = Some(configuration(1));
    for evaluation in &mut document.design.evaluations {
        evaluation.configuration = Some(configuration(1));
    }
    let before = document.resolved(&id("evaluation", 4)).unwrap();

    Editor::new(
        &mut document,
        &cadmpeg_ir::report::strictness::Strictness::default(),
    )
    .unwrap()
    .remove_member(&Member::Feature(feature(2)))
    .unwrap();

    assert_eq!(
        document.design_feature(&feature(2)),
        Err(EditError::UnknownFeature(feature(2)))
    );
    assert_eq!(
        document.design_parameter(&parameter_id(5)),
        Err(EditError::UnknownParameter(parameter_id(5))),
        "a parameter the feature owns goes with it"
    );
    assert_eq!(
        document.design.configurations[0].overrides,
        Overrides::default(),
        "so do the overrides keyed by a deleted record"
    );

    let keys: Vec<_> = document
        .design
        .evaluations
        .iter()
        .map(|evaluation| evaluation.id.clone())
        .collect();
    assert_eq!(keys, vec![id("evaluation", 1), id("evaluation", 4)]);
    assert_eq!(
        document.design.evaluations[1]
            .content
            .as_ref()
            .unwrap()
            .base,
        StateBase::Empty
    );
    assert_eq!(document.resolved(&id("evaluation", 4)).unwrap(), before);
    assert_eq!(status(&document, 4), EvaluationStatus::Stale);
    let Container::Ordered {
        members,
        folders,
        rollback: Some(rollback),
        ..
    } = &document.design.containers[0]
    else {
        panic!("ordered with a stated rollback");
    };
    assert_eq!(
        members,
        &vec![Member::Feature(feature(1)), Member::Feature(feature(3))]
    );
    assert_eq!(rollback, &Rollback::Before(Member::Feature(feature(3))));
    assert_eq!((folders[0].first, folders[0].last), (1, 1));
    let anchor = json::to_value(&document.design.parameters[2].definition).unwrap();
    let retargeted = json::to_value(Anchor::Pinned(after(1))).unwrap();
    assert!(
        anchor.to_string().contains(&retargeted.to_string()),
        "{anchor}"
    );
    assert_eq!(
        Editor::new(
            &mut document,
            &cadmpeg_ir::report::strictness::Strictness::default()
        )
        .unwrap()
        .remove_member(&Member::Feature(feature(2))),
        Err(EditError::NotAMember(Member::Feature(feature(2))))
    );
}

#[test]
fn removal_refuses_while_a_kept_record_names_a_deleted_one() {
    let mut document = timeline();
    document.design.parameters.push(DesignParameter {
        owner: Some(ParameterOwner::Feature(feature(2))),
        ..length(5, neutral("3[mm]", &[], &[]), Some(3.0))
    });
    document.design.parameters.push(length(
        6,
        neutral("$0 * 2", &[reference(5)], &[]),
        Some(6.0),
    ));
    let before = document.clone();
    assert_eq!(
        Editor::new(
            &mut document,
            &cadmpeg_ir::report::strictness::Strictness::default()
        )
        .unwrap()
        .remove_member(&Member::Feature(feature(2))),
        Err(EditError::Referenced(vec![parameter_id(6)
            .as_str()
            .to_owned()]))
    );
    assert_eq!(document, before, "a refused removal changes nothing");
}

fn generated_by(key: u32) -> TopoName {
    TopoName::Generated {
        kind: NameKind::Body,
        feature: feature(key),
        role: None,
        generator: None,
        index: None,
    }
}

#[test]
fn removal_strips_the_names_that_mention_a_deleted_feature() {
    let mut document = configured();
    let mut named = native_name("one");
    named.name = Some(generated_by(2));
    document.design.names =
        BTreeMap::from([(EntityRef::Body(id("body", 1)), named.clone())]).into();
    let mut two = native_name("two");
    two.name = Some(generated_by(2));
    let delta = &mut document.design.evaluations[0]
        .content
        .as_mut()
        .unwrap()
        .delta;
    delta.records.bodies.push(body(7));
    delta.names = BTreeMap::from([
        (EntityRef::Body(id("body", 2)), Some(two)),
        (
            EntityRef::Body(id("body", 7)),
            Some(NameEntry {
                name: Some(generated_by(2)),
                native: None,
            }),
        ),
    ]);

    Editor::new(
        &mut document,
        &cadmpeg_ir::report::strictness::Strictness::default(),
    )
    .unwrap()
    .remove_member(&Member::Feature(feature(2)))
    .unwrap();

    assert_eq!(
        document.design.names.entries()[&EntityRef::Body(id("body", 1))],
        native_name("one"),
        "the current geometry's entry keeps its native name"
    );
    let kept = &document.design.evaluations[0];
    assert_eq!(kept.id, id("evaluation", 5));
    assert_eq!(
        kept.content.as_ref().unwrap().delta.names,
        BTreeMap::from([
            (EntityRef::Body(id("body", 2)), Some(native_name("two"))),
            (EntityRef::Body(id("body", 7)), None),
        ]),
        "a kept state's entry loses the name, and one left with nothing goes"
    );
}

#[test]
fn removal_keeps_a_pick_whose_name_mentions_the_deleted_feature() {
    let mut document = timeline();
    let picked = Picked {
        target: PickTarget::Entity(generated_by(2)),
        context: None,
        native: None,
        domain: None,
        witness: None,
        resolved: None,
        resolution: None,
    };
    let lost = Measure {
        kind: MeasureKind::Length,
        of: MeasureTarget::Selection(Selection {
            at: Anchor::Current,
            picks: Picks::Named(Members::new(vec![picked]).unwrap()),
            native: None,
        }),
        cached: None,
    };
    document
        .design
        .parameters
        .push(length(8, neutral("@0", &[], &[lost]), None));
    let kept = document.design.parameters[2].clone();

    Editor::new(
        &mut document,
        &cadmpeg_ir::report::strictness::Strictness::default(),
    )
    .unwrap()
    .remove_member(&Member::Feature(feature(2)))
    .unwrap();

    assert_eq!(
        document.design_parameter(&parameter_id(8)).unwrap(),
        &kept,
        "the pick stays, and no longer resolves (D51)"
    );
}

#[test]
fn removing_an_unordered_member_removes_its_own_result() {
    let mut document = grouped();
    document.design.parameters.push(DesignParameter {
        owner: Some(ParameterOwner::Feature(feature(3))),
        ..length(3, neutral("@0", &[], &[measure(after(2), 4.0)]), Some(4.0))
    });
    let body_target = |key: u32| {
        cadmpeg_ir::references::InstanceTarget::new(cadmpeg_ir::attributes::AttributeTarget::Body(
            id("body", key),
        ))
    };
    document.model.attributes = vec![cadmpeg_ir::attributes::SourceAttribute {
        id: id("attribute", 2),
        target: body_target(2),
        name: "on two".to_owned(),
        values: Vec::new(),
    }];
    document.model.presentation_layers = vec![cadmpeg_ir::presentation::PresentationLayer {
        id: id("layer", 1),
        name: "Layer".to_owned(),
        parent: None,
        description: None,
        visible: None,
        items: [1, 2]
            .into_iter()
            .map(|key| {
                cadmpeg_ir::references::InstanceTarget::new(
                    cadmpeg_ir::presentation::PresentationItem::Body {
                        body: id("body", key),
                    },
                )
            })
            .collect(),
        native_ref: None,
    }];
    let resolved = document.resolved(&id("evaluation", 5)).unwrap();

    Editor::new(
        &mut document,
        &cadmpeg_ir::report::strictness::Strictness::default(),
    )
    .unwrap()
    .remove_member(&Member::Feature(feature(2)))
    .unwrap();

    let scope = &document.design.scopes[0];
    let positions: Vec<_> = scope
        .current
        .iter()
        .map(|current| current.at.clone())
        .collect();
    assert_eq!(positions, vec![after(1), after(3)]);
    let bodies: Vec<BodyId> = document
        .geometry
        .bodies
        .iter()
        .map(|body| body.id.clone())
        .collect();
    assert_eq!(bodies, vec![id("body", 1), id("body", 3)]);
    assert!(document.geometry.regions.is_empty());
    assert!(document.design.names.entries().is_empty());
    assert_eq!(
        document.model.product_definitions[0].bodies,
        vec![id::<BodyId>("body", 1), id("body", 3)]
    );
    let rebased = &document.design.evaluations[0];
    assert_eq!(rebased.content.as_ref().unwrap().base, StateBase::Empty);
    assert_eq!(document.resolved(&id("evaluation", 5)).unwrap(), resolved);
    let anchor = json::to_value(&document.design.parameters[0].definition).unwrap();
    let current = json::to_value(Anchor::Current).unwrap();
    assert!(
        anchor.to_string().contains(&current.to_string()),
        "{anchor}"
    );
    assert!(
        document.model.attributes.is_empty(),
        "an attribute on the deleted body goes"
    );
    assert_eq!(document.model.presentation_layers[0].items.len(), 1);
    let Container::Unordered { members, .. } = &document.design.containers[0] else {
        panic!("unordered");
    };
    assert!(!members.contains(&Member::Feature(feature(2))));
}

#[test]
fn unordered_removal_refuses_a_record_that_also_targets_kept_geometry() {
    let mut document = grouped();
    document.model.declared_measures = vec![cadmpeg_ir::declared_measures::DeclaredMeasure::new(
        id("declared-measure", 1),
        cadmpeg_ir::declared_measures::DeclaredTarget::Bodies {
            bodies: vec![id("body", 1), id("body", 2)],
        },
        cadmpeg_ir::declared_measures::DeclaredQuantity::Volume { value: real(1.0) },
    )];
    let before = document.clone();
    assert_eq!(
        Editor::new(
            &mut document,
            &cadmpeg_ir::report::strictness::Strictness::default()
        )
        .unwrap()
        .remove_member(&Member::Feature(feature(2))),
        Err(EditError::Referenced(vec![id::<String>(
            "declared-measure",
            1
        )]))
    );
    assert_eq!(document, before);
}

mod configuration_switch;
mod contract;
mod created_occurrences;
mod feature_overrides;
mod held_errors;
mod installed_states;
mod product_members;
mod rollback;
mod tessellations;
