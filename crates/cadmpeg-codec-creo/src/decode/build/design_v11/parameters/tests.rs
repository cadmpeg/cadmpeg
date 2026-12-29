// SPDX-License-Identifier: Apache-2.0
use cadmpeg_core::serde_erase::json;
use cadmpeg_ir::design::expr::ExpressionToken;
use cadmpeg_ir::design::ids::FeatureId;
use cadmpeg_ir::scalar::{Angle, Length};
use cadmpeg_test_support::ids::mint;

use super::*;
use crate::decode::parameter::test_support::{assignment, dimension};
use crate::feature::definitions::DimensionValue;

fn length(value: f64) -> Option<ParameterReading> {
    Length::new(value).map(ParameterReading::Length)
}

fn angle(value: f64) -> Option<ParameterReading> {
    Angle::new(value).map(ParameterReading::Angle)
}

fn real(value: f64) -> Option<ParameterReading> {
    FiniteReal::new(value).map(ParameterReading::Real)
}

fn read(key: u32, dimension_type: u32, reading: Option<ParameterReading>) -> Parameter {
    let mut parameter = dimension(key, DimensionValue::Undefined);
    parameter.reading = reading;
    if let ParameterSource::Dimension { dimension, .. } = &mut parameter.source {
        dimension.dimension_type = dimension_type;
    }
    parameter
}

fn depends(mut parameter: Parameter, targets: &[&Parameter]) -> Parameter {
    parameter.dependencies = targets.iter().map(|target| target.id.clone()).collect();
    parameter
}

fn declared(mut parameter: Parameter, unit: &str) -> Parameter {
    if let ParameterSource::Assignment { assignment, .. } = &mut parameter.source {
        assignment.target = crate::curve::CurveExpressionTarget::Parameter {
            name: parameter.name.clone(),
            declared_unit: Some(unit.to_owned()),
        };
    }
    parameter
}

fn scope() -> ProductDefinitionId {
    mint::<ProductDefinitionId>("creo:model:product_definition#root")
}

fn project_all(
    parameters: &[Parameter],
    length_unit: UnitSymbol,
) -> (Vec<DesignParameter>, Vec<LossNote>) {
    let mut ir = CadIr::empty();
    let mut losses = Vec::new();
    let scan = crate::test_support::empty_container_scan();
    let owners = Owners::new(&scan, &[], &[]).expect("owners");
    crate::decode::with_service_context(|ctx| {
        project(
            ctx,
            &mut ir,
            parameters,
            &owners,
            Some(length_unit),
            &scope(),
            &mut losses,
        )
    })
    .expect("projection");
    (ir.design.parameters, losses)
}

fn project_one(parameter: &Parameter) -> DesignParameter {
    project_in(parameter, UnitSymbol::Mm)
}

fn project_in(parameter: &Parameter, length_unit: UnitSymbol) -> DesignParameter {
    let (projected, _) = project_all(std::slice::from_ref(parameter), length_unit);
    projected.into_iter().next().expect("one parameter")
}

fn project_last(parameters: &[&Parameter]) -> DesignParameter {
    let owned = parameters
        .iter()
        .map(|parameter| (*parameter).clone())
        .collect::<Vec<_>>();
    let (projected, _) = project_all(&owned, UnitSymbol::Mm);
    projected.into_iter().next_back().expect("one parameter")
}

fn reference(parameter: &Parameter) -> ParameterRef {
    ParameterRef::new(RefTarget::Parameter(parameter.id.clone()))
}

fn neutral_text(parameter: &DesignParameter) -> String {
    match &parameter.definition {
        ParameterDefinition::Expression(expression @ Expression::Neutral(_)) => {
            json::to_value(expression).expect("serialize")["value"]["text"]
                .as_str()
                .expect("canonical text")
                .to_owned()
        }
        other => panic!("not a neutral expression: {other:?}"),
    }
}

fn source_tokens(parameter: &DesignParameter) -> &[ExpressionToken<ParameterRef>] {
    match &parameter.definition {
        ParameterDefinition::Expression(Expression::Source {
            dialect: ExpressionDialect::Creo,
            tokens,
            ..
        }) => tokens,
        other => panic!("not a Creo source expression: {other:?}"),
    }
}

fn source_unplaced(parameter: &DesignParameter) -> &[ParameterRef] {
    match &parameter.definition {
        ParameterDefinition::Expression(Expression::Source { unplaced, .. }) => unplaced,
        other => panic!("not a source expression: {other:?}"),
    }
}

/// §5.12: a value stored with no text is a literal in the definition's
/// authoring unit, the shortest decimal of the stored value at 15 digits.
#[test]
fn a_section_dimension_is_the_literal_of_its_stored_number() {
    let projected = project_in(&read(1, 1, length(7.62)), UnitSymbol::In);
    assert_eq!(neutral_text(&projected), "0.3[in]");
    assert_eq!(projected.kind, Some(ValueKind::Quantity(Quantity::LENGTH)));
    assert_eq!(
        projected.value,
        Some(ParameterValue::Number(
            FiniteReal::new(7.62).expect("value")
        ))
    );
    assert_eq!(projected.unit, None);
    assert_eq!(projected.scope, scope());
    assert_eq!(
        projected.owner,
        Some(ParameterOwner::Feature(mint::<FeatureId>(
            "creo:model:feature#40"
        )))
    );
    assert_eq!(
        neutral_text(&project_one(&read(2, 1, length(25.4)))),
        "25.4[mm]"
    );
    assert_eq!(
        neutral_text(&project_in(&read(3, 1, length(12.5)), UnitSymbol::Cm)),
        "1.25[cm]"
    );
    assert_eq!(
        neutral_text(&project_one(&read(4, 10, angle(0.5)))),
        "0.5[rad]"
    );
    assert_eq!(
        neutral_text(&project_one(&read(6, 1, length(0.0)))),
        "0[mm]"
    );
}

#[test]
fn a_bracketed_unit_and_a_declared_unit_name_the_literal_unit() {
    let projected = project_one(&assignment(1, "copy", "25.4[mm]", length(25.4)));
    assert_eq!(neutral_text(&projected), "25.4[mm]");
    let projected = project_one(&assignment(3, "copy", "1[in]", length(25.0)));
    assert_eq!(
        source_tokens(&projected),
        [ExpressionToken::Text("1[in]".to_owned())],
        "a written unit the value does not confirm stays source text"
    );
    let projected = project_one(&declared(assignment(2, "span", "2", length(50.8)), "inch"));
    assert_eq!(neutral_text(&projected), "2[in]");
    assert_eq!(projected.unit, Some(UnitSymbol::In.into()));
}

#[test]
fn resolved_dependencies_are_references_matched_without_case() {
    let target = assignment(1, "span", "2", length(2.0));
    let relation = depends(
        assignment(2, "copy", "SPAN+d3:1+1[span]", length(3.0)),
        &[&target],
    );
    let projected = project_last(&[&target, &relation]);
    assert_eq!(
        source_tokens(&projected),
        [
            ExpressionToken::Reference(reference(&target)),
            ExpressionToken::Text("+d3:1+1[span]".to_owned()),
        ]
    );
    assert!(source_unplaced(&projected).is_empty());
}

#[test]
fn a_name_in_quoted_text_is_no_reference() {
    let target = assignment(1, "A", "2", real(2.0));
    let relation = depends(
        assignment(2, "sum", "strlen(\"A\")+A", real(3.0)),
        &[&target],
    );
    let projected = project_last(&[&target, &relation]);
    assert_eq!(
        source_tokens(&projected),
        [
            ExpressionToken::Text("strlen(\"A\")+".to_owned()),
            ExpressionToken::Reference(reference(&target)),
        ]
    );
}

#[test]
fn a_relation_that_is_one_reference_is_neutral_where_the_kinds_agree() {
    let target = assignment(1, "span", "2", length(2.0));
    let copy = depends(assignment(2, "copy", "SPAN", length(2.0)), &[&target]);
    let projected = project_last(&[&target, &copy]);
    assert_eq!(
        projected.definition,
        ParameterDefinition::Expression(Expression::Neutral(Neutral(Node::Reference(reference(
            &target
        )))))
    );

    let turn = depends(assignment(3, "turn", "SPAN", angle(2.0)), &[&target]);
    let projected = project_last(&[&target, &turn]);
    assert_eq!(
        source_tokens(&projected),
        [ExpressionToken::Text("SPAN".to_owned())],
        "a reference of another kind stays text, so the source holds a text token"
    );
    assert_eq!(source_unplaced(&projected), [reference(&target)]);
}

/// §5.13: a dependency whose place in the text is not read is stated beside
/// the text.
#[test]
fn a_dependency_the_text_does_not_place_is_unplaced() {
    let one = assignment(1, "x", "1", real(1.0));
    let two = assignment(2, "X", "2", real(2.0));
    let sum = depends(assignment(3, "sum", "x+1", real(3.0)), &[&one, &two]);
    let projected = project_last(&[&one, &two, &sum]);
    assert_eq!(
        source_tokens(&projected),
        [ExpressionToken::Text("x+1".to_owned())],
        "a name two dependencies have places neither"
    );
    assert_eq!(
        source_unplaced(&projected),
        [reference(&one), reference(&two)]
    );
}

#[test]
fn the_names_a_relation_leaves_out_as_a_cycle_are_named_in_the_note() {
    let payload = b"\xe0\x00entity(crv_fr_eqn)\0\xe3\xe0\x01id\0\x07\
        \xe0\x0aexpression\0\xf8\x04r=a\0a=r\0theta=t*360\0z=1\0"
        .to_vec();
    let data = crate::test_support::build_prt("c", &[("DEPDB_DATA", payload)]);
    let result = crate::test_support::decode_prt(&data);
    let [r, a, _, _] = result.ir().design.parameters.as_slice() else {
        panic!("four curve-expression parameters");
    };
    let notes = result
        .report()
        .losses
        .iter()
        .filter(|loss| loss.code == CreoLossCode::DesignParameterReferenceAsText.kind())
        .collect::<Vec<_>>();
    let [note] = notes.as_slice() else {
        panic!("one note: {:?}", result.report().losses);
    };
    assert_eq!(
        note.message,
        format!(
            "Parameters hold a parameter that closes a cycle of their relation as text and \
             state no dependency on it (each with the names it holds as text): \
             {} (cyclic a), {} (cyclic r)",
            r.id, a.id
        )
    );
}

#[test]
fn all_cyclic_relation_parameters_are_named_across_notes() {
    let parameters = (1..=10)
        .map(|key| {
            let mut param = assignment(key, &format!("p{key}"), "1", real(1.0));
            if let ParameterSource::Assignment { cyclic, .. } = &mut param.source {
                cyclic.push(format!("p{}", (key % 10) + 1));
            }
            param
        })
        .collect::<Vec<_>>();
    let (_, losses) = project_all(&parameters, UnitSymbol::Mm);
    let combined = losses
        .iter()
        .filter(|loss| loss.code == CreoLossCode::DesignParameterReferenceAsText.kind())
        .map(|loss| loss.message.as_str())
        .collect::<Vec<_>>()
        .join("\n");
    for key in 1..=10 {
        assert!(
            combined.contains(&format!("creo:featdefs:parameter#917:{key}")),
            "missing parameter {key} in: {combined}"
        );
    }
}

#[test]
fn duplicate_dimension_rows_for_one_owner_get_no_colliding_position() {
    let first = read(1, 1, length(5.0));
    let second = read(2, 1, length(6.0));
    let scan = crate::test_support::empty_container_scan();
    let owners = Owners::new(&scan, &[], &[]).expect("owners");
    let params = [first, second];
    let assigned = positions(&params, &owners);
    assert!(
        assigned.is_empty(),
        "duplicate dimension row 0 should not assign colliding positions: {assigned:?}"
    );
}
