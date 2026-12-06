// SPDX-License-Identifier: Apache-2.0
use cadmpeg_core::serde_erase::json;
use cadmpeg_ir::design::ids::FeatureId;
use cadmpeg_ir::design::ids::{SketchConstraintId, SketchEntityId, SketchId};
use cadmpeg_ir::design::ops::sketch::{Planar, SketchConstraint};
use cadmpeg_ir::scalar::{Angle, Length};

use super::*;
use crate::curve::CurveExpressionQuantity;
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

/// A section dimension of a type with a reading.
fn read(key: u32, dimension_type: u32, reading: Option<ParameterReading>) -> Parameter {
    let mut parameter = dimension(key, DimensionValue::Undefined);
    parameter.reading = reading;
    if let ParameterSource::Dimension { dimension, .. } = &mut parameter.source {
        dimension.dimension_type = dimension_type;
    }
    parameter
}

/// An assignment whose dependencies are `targets`.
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
    ProductDefinitionId::mint("creo:model:product_definition#root").expect("scope id")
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
            length_unit,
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

/// The design parameter of the last of `parameters`.
fn project_last(parameters: &[&Parameter]) -> DesignParameter {
    let owned = parameters
        .iter()
        .map(|parameter| (*parameter).clone())
        .collect::<Vec<_>>();
    let (projected, _) = project_all(&owned, UnitSymbol::Mm);
    projected.into_iter().next_back().expect("one parameter")
}

fn reference(parameter: &Parameter) -> ParameterRef {
    ParameterRef {
        target: RefTarget::Parameter(parameter.id.clone()),
        through: None,
    }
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
        Some(ParameterOwner::Feature(
            FeatureId::mint("creo:model:feature#40").expect("owner")
        ))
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

/// A dimension whose type gives no unit states its stored number, and no kind
/// and no tree.
#[test]
fn a_dimension_of_a_type_with_no_unit_states_no_kind() {
    let parameter = read(5, 99, real(3.0));
    let (projected, losses) = project_all(std::slice::from_ref(&parameter), UnitSymbol::Mm);
    let projected = &projected[0];
    assert_eq!(projected.kind, None);
    assert_eq!(
        projected.value,
        Some(ParameterValue::Number(FiniteReal::new(3.0).expect("value")))
    );
    assert!(source_tokens(projected).is_empty());
    let note = losses
        .iter()
        .find(|loss| loss.code == CreoLossCode::DesignParameterKindUnresolved.kind())
        .expect("unresolved kind loss");
    assert!(note.message.contains(parameter.id.as_str()));
    assert!(note.message.contains("type 99"));

    let unread = project_one(&read(6, 99, None));
    assert_eq!((unread.kind, unread.value), (None, None));
}

/// A relation that is one reference to a parameter of no kind stays text.
#[test]
fn a_reference_between_parameters_of_no_kind_is_no_tree() {
    let target = assignment(1, "x", "a+1", None);
    let copy = depends(assignment(2, "y", "X", None), &[&target]);
    let projected = project_last(&[&target, &copy]);
    assert_eq!(projected.kind, None);
    assert_eq!(
        source_tokens(&projected),
        [ExpressionToken::Text("X".to_owned())]
    );
    assert_eq!(source_unplaced(&projected), [reference(&target)]);
}

#[test]
fn a_negative_stored_number_is_a_negated_literal() {
    let projected = project_one(&read(1, 1, length(-2.5)));
    let ParameterDefinition::Expression(Expression::Neutral(Neutral(Node::Unary {
        op: UnaryOp::Negate,
        operand,
    }))) = &projected.definition
    else {
        panic!("a negated literal");
    };
    assert_eq!(
        **operand,
        Node::Number {
            value: NonNegativeReal::new(2.5).expect("magnitude"),
            unit: single(UnitSymbol::Mm),
        }
    );
}

/// §3.3: an unread value is text of which nothing is read, and the kind is
/// the quantity the dimension's type measures.
#[test]
fn an_unread_dimension_states_its_kind_and_no_value() {
    for (dimension_type, quantity) in [(1, Quantity::LENGTH), (10, Quantity::ANGLE)] {
        let projected = project_one(&read(1, dimension_type, None));
        assert!(source_tokens(&projected).is_empty());
        assert_eq!(projected.kind, Some(ValueKind::Quantity(quantity)));
        assert_eq!(projected.value, None);
    }
}

#[test]
fn a_bare_relation_literal_with_no_declared_unit_stays_source_text() {
    let projected = project_one(&assignment(1, "span", "1", length(25.4)));
    assert_eq!(
        source_tokens(&projected),
        [ExpressionToken::Text("1".to_owned())]
    );
    assert_eq!(projected.kind, Some(ValueKind::Quantity(Quantity::LENGTH)));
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
    assert_eq!(projected.unit, Some(single(UnitSymbol::In)));
}

/// §5.12: the kind is the declared quantity, also where no value is read.
#[test]
fn a_relation_without_a_value_has_the_quantity_of_its_declared_unit() {
    let projected = project_one(&declared(assignment(1, "span", "x+1", None), "inch"));
    assert_eq!(projected.kind, Some(ValueKind::Quantity(Quantity::LENGTH)));
    assert_eq!(projected.unit, Some(single(UnitSymbol::In)));
    assert_eq!(projected.value, None);
    let projected = project_one(&assignment(2, "count", "x+1", None));
    assert_eq!(projected.kind, None, "a relation with no unit and no value");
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
fn an_evaluated_quantity_states_its_exponents_and_a_temperature_is_native() {
    let quantity =
        |value, powers| CurveExpressionQuantity::new(value, powers).map(ParameterReading::Quantity);
    let projected = project_one(&assignment(
        1,
        "stress",
        "2",
        quantity(2000.0, [-1, 1, -2, 0, 0]),
    ));
    assert_eq!(
        projected.kind,
        Some(ValueKind::Quantity(Quantity {
            length: -1,
            mass: 1,
            angle: 0,
            time: -2
        }))
    );
    assert_eq!(
        projected.value,
        Some(ParameterValue::Number(
            FiniteReal::new(2000.0).expect("value")
        ))
    );
    let projected = project_one(&assignment(
        2,
        "freezing",
        "0",
        quantity(0.0, [0, 0, 0, 0, 1]),
    ));
    assert!(matches!(projected.kind, Some(ValueKind::Native(_))));
    assert_eq!(projected.value, None);
    assert!(matches!(
        projected.definition,
        ParameterDefinition::Expression(Expression::Source { .. })
    ));
}

fn radial(key: &str, measure: RadialMeasure, parameter: &ParameterId) -> SketchConstraint<Planar> {
    SketchConstraint {
        id: SketchConstraintId::mint(format!("creo:model:sketch_constraint#917:{key}"))
            .expect("constraint id"),
        sketch: SketchId::mint("creo:model:sketch#917").expect("sketch id"),
        relation: SketchRelation::Radial {
            of: SketchEntityId::mint("creo:model:sketch_entity#917:arc").expect("entity id"),
            measure,
            value: Dimension::Parameter(parameter.clone()),
        },
        name: None,
        active: None,
        native_options: BTreeMap::new(),
        source_settings: BTreeMap::new(),
        native_ref: None,
    }
}

#[test]
fn a_radial_dimension_presentation_is_stated_only_where_the_dimension_differs() {
    let displayed = |key, dimension_type| project_one(&read(key, dimension_type, length(5.0)));
    let mut ir = CadIr::empty();
    ir.design.parameters = vec![
        displayed(1, 3),
        displayed(2, 4),
        displayed(3, 4),
        displayed(4, 3),
    ];
    let ids = ir
        .design
        .parameters
        .iter()
        .map(|parameter| parameter.id.clone())
        .collect::<Vec<_>>();
    ir.design.sketch_constraints = vec![
        radial("1", RadialMeasure::Radius, &ids[0]),
        radial("2", RadialMeasure::Diameter, &ids[1]),
        radial("3", RadialMeasure::Radius, &ids[2]),
    ];
    omit_measured_display(&mut ir);
    let displays = ir
        .design
        .parameters
        .iter()
        .map(|parameter| parameter.display)
        .collect::<Vec<_>>();
    assert_eq!(
        displays,
        [
            None,
            None,
            Some(DimensionDisplay::Diameter),
            Some(DimensionDisplay::Radius)
        ]
    );
}

fn cyclic(key: u32) -> Parameter {
    let mut parameter = assignment(key, &format!("turn{key}"), "SPAN", angle(2.0));
    if let ParameterSource::Assignment { cyclic, .. } = &mut parameter.source {
        cyclic.push("SPAN".to_owned());
    }
    parameter
}

#[test]
fn the_parameters_that_hold_a_cycle_as_text_are_named_in_one_note() {
    let turns = (2..=10).map(cyclic).collect::<Vec<_>>();
    let (_, losses) = project_all(&turns, UnitSymbol::Mm);
    let [note] = losses.as_slice() else {
        panic!("one note: {losses:?}");
    };
    assert_eq!(
        note.code,
        CreoLossCode::DesignParameterReferenceAsText.kind()
    );
    let named = turns[..8]
        .iter()
        .map(|turn| format!("{} (cyclic SPAN)", turn.id))
        .collect::<Vec<_>>()
        .join(", ");
    assert_eq!(
        note.message,
        format!(
            "9 parameters hold a parameter that closes a cycle of their relation as text and \
             state no dependency on it (each with the names it holds as text): {named}, ..."
        )
    );
}

#[test]
fn the_names_a_relation_leaves_out_as_a_cycle_are_named_in_the_note() {
    use cadmpeg_ir::codec::{Codec, DecodeOptions};

    let payload = b"\xe0\x00entity(crv_fr_eqn)\0\xe3\xe0\x01id\0\x07\
        \xe0\x0aexpression\0\xf8\x04r=a\0a=r\0theta=t*360\0z=1\0"
        .to_vec();
    let data = crate::test_support::build_prt("c", &[("DEPDB_DATA", payload)]);
    let result = crate::CreoCodec
        .decode(&mut std::io::Cursor::new(data), &DecodeOptions::default())
        .expect("decode");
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
            "2 parameters hold a parameter that closes a cycle of their relation as text and \
             state no dependency on it (each with the names it holds as text): \
             {} (cyclic a), {} (cyclic r)",
            r.id, a.id
        )
    );
}

#[test]
fn a_relation_that_states_every_dependency_has_no_note() {
    let target = assignment(1, "span", "2", length(2.0));
    let copy = depends(assignment(2, "copy", "SPAN", length(2.0)), &[&target]);
    let turn = depends(assignment(3, "turn", "SPAN", angle(2.0)), &[&target]);
    let (_, losses) = project_all(&[target, copy, turn], UnitSymbol::Mm);
    assert!(losses.is_empty(), "{losses:?}");
}

/// A section dimension takes its row in its definition's dimension table,
/// and the dimensions of an owner fed by two tables state no position.
#[test]
fn a_section_dimension_is_placed_by_its_table_row() {
    let placed = |key, table, place| {
        let mut parameter = read(key, 1, length(1.0));
        if let ParameterSource::Dimension {
            definition, row, ..
        } = &mut parameter.source
        {
            *definition = table;
            *row = place;
        }
        parameter
    };
    let positions = |parameters: &[Parameter]| {
        let (projected, _) = project_all(parameters, UnitSymbol::Mm);
        projected
            .iter()
            .map(|parameter| parameter.position)
            .collect::<Vec<_>>()
    };
    assert_eq!(
        positions(&[placed(1, 7, 1), placed(2, 7, 0)]),
        [Some(1), Some(0)]
    );
    assert_eq!(positions(&[placed(1, 7, 1), placed(2, 8, 0)]), [None, None]);
}

#[test]
fn curve_assignments_keep_source_order_not_dependency_order() {
    let placed = |key, offset, ordinal| {
        let mut parameter = assignment(key, &format!("p{key}"), "1", real(1.0));
        parameter.ordinal = ordinal;
        if let ParameterSource::Assignment { assignment, .. } = &mut parameter.source {
            assignment.offset = offset;
        }
        parameter
    };
    let positions = |parameters: &[Parameter]| {
        let (projected, _) = project_all(parameters, UnitSymbol::Mm);
        projected
            .iter()
            .map(|parameter| parameter.position)
            .collect::<Vec<_>>()
    };
    assert_eq!(
        positions(&[placed(1, 20, 0), placed(2, 10, 1)]),
        [Some(1), Some(0)]
    );
    assert_eq!(
        positions(&[placed(1, 10, 0), placed(2, 10, 1)]),
        [None, None]
    );
    assert_eq!(
        positions(&[placed(1, 10, 0), read(2, 1, length(1.0))]),
        [None, None]
    );
}
