// SPDX-License-Identifier: Apache-2.0
//! The parameter, expression, program, dimension, tolerance, and cache rules
//! of part 10 on variations of the fixture document.

use std::collections::BTreeMap;
use std::f64::consts::FRAC_PI_2;

use cadmpeg_core::text::NonBlankString;

use crate::validate::design::fixture::{
    assert_finding, assert_no_design_finding, assert_no_finding, assert_warning, design_findings,
};
use cadmpeg_ir::design::configuration::{DefinitionOverride, PartNumber};
use cadmpeg_ir::design::construction::{Construction, FrameAxis, PostStep};
use cadmpeg_ir::design::dimension::{Dimension, ParameterRef, RefTarget};
use cadmpeg_ir::design::expr::{
    parse, Expression, ExpressionDialect, ExpressionToken, Measure, MeasureKind, MeasureTarget,
    Neutral,
};
use cadmpeg_ir::design::feature::{FeatureOperation, FuzzyTolerance};
use cadmpeg_ir::design::ids::ParameterId;
use cadmpeg_ir::design::ops::shared::{Law, Limit, Span};
use cadmpeg_ir::design::ops::sheet_metal::{
    AngleRange, BendAllowance, BendEquations, BendQuantity, BendSpec, BendTableAngle,
    SheetMetalRule,
};
use cadmpeg_ir::design::ops::sketch::{SketchConstraint, SketchRelation};
use cadmpeg_ir::design::ops::surface::{CurveDefinition, CurveFeature, EquationCoordinates};
use cadmpeg_ir::design::ops::swept::Extrude;
use cadmpeg_ir::design::options::SolidOutput;
use cadmpeg_ir::design::parameter::{
    Deviations, ParameterDefinition, ParameterOwner, ParameterValue, Tolerance,
};
use cadmpeg_ir::design::parameter::{FitZone, LimitsAndFits};
use cadmpeg_ir::design::program::{ParameterProgram, ProgramBody, Statement};
use cadmpeg_ir::design::selection::{Anchor, OccurrencePath, Picks, Selection};
use cadmpeg_ir::design::spreadsheet::Spreadsheet;
use cadmpeg_ir::design::units::{Quantity, Unit, UnitSymbol, ValueKind};
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::ids::ProductDefinitionId;
use cadmpeg_ir::products::{
    AngularGeneral, GeneralTolerance, LinearGeneral, LinearGeneralClass, ProductDefinition, Storage,
};
use cadmpeg_ir::report::Severity;
use cadmpeg_ir::scalar::{Angle, FiniteReal, Length, PositiveReal};
use cadmpeg_ir::test_support::design::{document, feature, id, parameter, unresolved};
use cadmpeg_ir::ExternalDocument;

const LENGTH: ValueKind = ValueKind::Quantity(Quantity::LENGTH);

fn reference(key: &str) -> ParameterRef {
    ParameterRef::new(RefTarget::Parameter(id("parameter", key)))
}

fn neutral(text: &str, refs: &[ParameterRef]) -> Neutral {
    Neutral(parse(text, refs, &[]).unwrap())
}

fn expression(text: &str, refs: &[ParameterRef]) -> ParameterDefinition {
    ParameterDefinition::Expression(Expression::Neutral(neutral(text, refs)))
}

fn number(value: f64) -> ParameterValue {
    ParameterValue::Number(FiniteReal::new(value).unwrap())
}

fn with_width() -> CadIr {
    let mut ir = document();
    let mut width = parameter("width", LENGTH);
    width.definition = expression("2[mm]", &[]);
    width.value = Some(number(2.0));
    ir.design.parameters.push(width);
    ir
}

#[test]
fn names_are_unique_per_scope_and_owner() {
    let mut ir = with_width();
    let mut again = ir.design.parameters[0].clone();
    again.id = id("parameter", "again");
    ir.design.parameters.push(again.clone());
    assert_finding(&ir, "design.parameters-scope-named");
    again.owner = Some(ParameterOwner::Feature(feature("extrude")));
    ir.design.parameters[1] = again;
    assert_no_design_finding(&ir);
    ir.design.parameters[1].name = None;
    assert_finding(&ir, "design.parameter-states-no-name-no-spreadsheet-cell");
}

#[test]
fn positions_are_distinct_per_scope_and_owner() {
    let mut ir = with_width();
    ir.design.parameters[0].position = Some(0);
    let mut again = ir.design.parameters[0].clone();
    again.id = id("parameter", "again");
    again.name = NonBlankString::new("again".to_owned());
    ir.design.parameters.push(again);
    assert_finding(&ir, "design.parameters-position-distinct");
    ir.design.parameters[1].position = Some(1);
    assert_no_design_finding(&ir);
    ir.design.parameters[1].position = Some(0);
    ir.design.parameters[1].owner = Some(ParameterOwner::Feature(feature("extrude")));
    assert_no_design_finding(&ir);
}

#[test]
fn a_cell_parameter_states_no_position() {
    use cadmpeg_ir::design::spreadsheet::{CellAddress, SpreadsheetCell};
    let mut ir = with_width();
    let mut sheet = unresolved(
        "sheet",
        cadmpeg_ir::design::feature::OperationFamily::Spreadsheet,
    );
    sheet.definition.operation = FeatureOperation::Spreadsheet(id("spreadsheet", "sheet"));
    ir.design.features.push(sheet);
    ir.design.spreadsheets.push(
        Spreadsheet::new(
            id("spreadsheet", "sheet"),
            vec![SpreadsheetCell {
                address: CellAddress::new(1, 1).unwrap(),
                parameter: id("parameter", "width"),
            }],
            Vec::new(),
            Vec::new(),
            Vec::new(),
            None,
        )
        .unwrap(),
    );
    let clean = design_findings(&ir);
    ir.design.parameters[0].position = Some(0);
    let findings = design_findings(&ir);
    assert!(
        findings
            .iter()
            .any(|finding| finding.rule.as_str() == "design.parameter-cell-position"),
        "{findings:#?}"
    );
    assert_eq!(findings.len(), clean.len() + 1, "{findings:#?}");
}

fn bind_weight(ir: &mut CadIr, key: &str, value: fn(ParameterId) -> Dimension<PositiveReal>) {
    ir.design.sketch_constraints.push(SketchConstraint::new(
        id("sketch-constraint", key),
        id("sketch", "profile"),
        SketchRelation::Weight {
            pole: id("sketch-entity", "pole"),
            value: value(id("parameter", key)),
        },
    ));
}

#[test]
fn a_parameter_a_sketch_dimension_binds_needs_no_name() {
    let mut ir = with_width();
    ir.design.parameters[0].name = None;
    assert_finding(&ir, "design.parameter-states-no-name-no-spreadsheet-cell");
    bind_weight(&mut ir, "width", Dimension::Parameter);
    let findings = design_findings(&ir);
    assert!(
        !findings.iter().any(|finding| finding.rule.as_str()
            == "design.parameter-states-no-name-no-spreadsheet-cell"),
        "{findings:#?}"
    );
}

#[test]
fn owners_belong_to_the_scope() {
    let mut ir = with_width();
    ir.design.parameters[0].owner = Some(ParameterOwner::Feature(feature("missing")));
    assert_finding(&ir, "design.parameter-owner-no-feature-design");
    ir.design.parameters[0].owner = Some(ParameterOwner::Container(id("container", "timeline")));
    assert_no_design_finding(&ir);
    ir.design.parameters[0].owner = Some(ParameterOwner::Attribute(id("attribute", "missing")));
    assert_finding(&ir, "design.parameter-owner-no-model-attribute-value");
}

#[test]
fn values_and_units_follow_the_kind() {
    let mut ir = with_width();
    ir.design.parameters[0].value = Some(ParameterValue::Boolean(true));
    assert_finding(&ir, "design.parameter-value-does-not-follow-kind");
    let mut ir = with_width();
    ir.design.parameters[0].unit = Some(Unit::from(UnitSymbol::Deg));
    assert_finding(&ir, "design.parameter-unit-quantity-not-kind");
    ir.design.parameters[0].unit = Some(Unit::from(UnitSymbol::In));
    assert_no_design_finding(&ir);
}

#[test]
fn each_sheet_is_named_by_one_feature_that_owns_its_cells() {
    let mut ir = with_width();
    let sheet = Spreadsheet::new(
        id("spreadsheet", "sheet"),
        Vec::new(),
        Vec::new(),
        Vec::new(),
        Vec::new(),
        None,
    )
    .unwrap();
    ir.design.spreadsheets.push(sheet);
    assert_finding(
        &ir,
        "design.spreadsheet-named-no-feature-spreadsheet-operation",
    );
    let mut ir = with_width();
    let mut cells = unresolved(
        "cells",
        cadmpeg_ir::design::feature::OperationFamily::Spreadsheet,
    );
    cells.definition.operation = FeatureOperation::Spreadsheet(id("spreadsheet", "missing"));
    ir.design.features.push(cells);
    assert_finding(&ir, "design.feature-spreadsheet-no-spreadsheet-design");
}

#[test]
fn expressions_type_check_and_resolve() {
    let mut ir = with_width();
    ir.design.parameters[0].definition = expression("1[mm] + 1[deg]", &[]);
    assert_finding(&ir, "design.expression-does-not-type-check");
    ir.design.parameters[0].definition = expression("$0 * 2", &[reference("missing")]);
    assert_finding(&ir, "design.expression-references-no-parameter-design");
    ir.design.parameters[0].definition = ParameterDefinition::Expression(Expression::Source {
        dialect: ExpressionDialect::Fusion,
        tokens: vec![ExpressionToken::Reference(reference("width"))],
        unplaced: Vec::new(),
    });
    assert_finding(&ir, "design.source-expression-holds-no-text-token");
    ir.design.parameters[0].definition = ParameterDefinition::Expression(Expression::Source {
        dialect: ExpressionDialect::Fusion,
        tokens: Vec::new(),
        unplaced: Vec::new(),
    });
    assert_no_finding(&ir, "design.source-expression-holds-no-text-token");
    assert_no_finding(&ir, "design.source-expression-repeats-unplaced-reference");
    let unplaced = |tokens, unplaced| {
        ParameterDefinition::Expression(Expression::Source {
            dialect: ExpressionDialect::Creo,
            tokens,
            unplaced,
        })
    };
    let text = || ExpressionToken::Text("2".to_owned());
    ir.design.parameters[0].definition = unplaced(vec![text()], vec![reference("missing")]);
    assert_finding(&ir, "design.expression-references-no-parameter-design");
    for repeated in [
        unplaced(vec![text()], vec![reference("width"), reference("width")]),
        unplaced(
            vec![text(), ExpressionToken::Reference(reference("width"))],
            vec![reference("width")],
        ),
    ] {
        ir.design.parameters[0].definition = repeated;
        assert_finding(&ir, "design.source-expression-repeats-unplaced-reference");
    }
    let mut ir = with_width();
    let mut flag = parameter("flag", ValueKind::Boolean);
    flag.definition = expression("$0", &[reference("width")]);
    ir.design.parameters.push(flag);
    assert_finding(&ir, "design.expression-root-does-not-parameter-kind");
}

#[test]
fn measures_are_anchored_and_sized() {
    let mut ir = with_width();
    let measure = Measure::new(
        MeasureKind::Distance,
        MeasureTarget::Selection(Selection::new(Anchor::Input, Picks::Unread)),
    );
    ir.design.parameters[0].definition = ParameterDefinition::Expression(Expression::Neutral(
        Neutral(parse("@0", &[], &[measure]).unwrap()),
    ));
    assert_finding(&ir, "design.measure-anchored-input-outside-feature-owned");
    ir.design.parameters[0].owner = Some(ParameterOwner::Feature(feature("extrude")));
    assert_no_design_finding(&ir);
}

#[test]
fn reference_cycles_are_warnings() {
    let mut ir = with_width();
    ir.design.parameters[0].definition = expression("$0 + 1[mm]", &[reference("width")]);
    ir.design.parameters[0].value = None;
    assert_warning(&ir, "design.parameters-reference-other-cycle");
    assert!(design_findings(&ir)
        .iter()
        .all(|finding| finding.severity == Severity::Warning));
}

#[test]
fn dimensions_bind_parameters_of_their_scope() {
    let mut ir = with_width();
    ir.design.features[0].suppressed = Some(Dimension::Parameter(id("parameter", "missing")));
    assert_finding(&ir, "design.dimension-binds-no-parameter-design");
    let mut ir = with_width();
    let mut flag = parameter("flag", ValueKind::Boolean);
    flag.scope = id("definition", "other");
    flag.definition = expression("false", &[]);
    ir.design.parameters.push(flag);
    ir.design.features[0].suppressed = Some(Dimension::Parameter(id("parameter", "flag")));
    assert_finding(&ir, "design.dimension-binds-parameter-not-owner-scope");
}

#[test]
fn driven_parameters_are_bound() {
    let mut ir = with_width();
    ir.design.parameters.push(parameter("measured", LENGTH));
    assert_warning(&ir, "design.driven-parameter-bound-no-dimension");
    bind_weight(&mut ir, "measured", Dimension::Negated);
    let findings = design_findings(&ir);
    assert!(
        !findings
            .iter()
            .any(|finding| finding.rule.as_str() == "design.driven-parameter-bound-no-dimension"),
        "{findings:#?}"
    );
    assert_finding(&ir, "design.dimension-binds-kind");
}

fn extruding(depth: Dimension<Length>) -> CadIr {
    let mut ir = with_width();
    let mut flag = parameter("flag", ValueKind::Boolean);
    flag.definition = expression("false", &[]);
    flag.value = Some(ParameterValue::Boolean(false));
    ir.design.parameters.push(flag);
    ir.design.features[0].definition.operation = FeatureOperation::Extrude(Box::new(Extrude {
        span: Some(Span::Between {
            start: Box::new(Limit::AtOrigin),
            end: Box::new(Limit::Amount(depth)),
        }),
        ..Extrude::new(
            Selection::new(Anchor::Input, Picks::Unread),
            SolidOutput::new(),
        )
    }));
    ir
}

#[test]
fn a_feature_dimension_binds_a_parameter_of_its_value_type() {
    let ir = extruding(Dimension::Parameter(id("parameter", "flag")));
    assert_finding(&ir, "design.dimension-binds-kind");
    let mut ir = with_width();
    ir.design.features[0].definition.fuzzy_tolerance = Some(FuzzyTolerance::Explicit(
        Dimension::Negated(id("parameter", "width")),
    ));
    assert_warning(&ir, "design.dimension-binds-cached-value-does-not");
    let mut ir = with_width();
    ir.design.parameters[0].definition = expression("-2[mm]", &[]);
    ir.design.parameters[0].value = Some(number(-2.0));
    ir.design.features[0].definition.fuzzy_tolerance = Some(FuzzyTolerance::Explicit(
        Dimension::Parameter(id("parameter", "width")),
    ));
    assert_warning(&ir, "design.dimension-binds-cached-value-does-not");
}

#[test]
fn a_positive_dimension_binds_a_negative_parameter_through_negated() {
    let mut ir = with_width();
    ir.design.parameters[0].definition = expression("-2[mm]", &[]);
    ir.design.parameters[0].value = Some(number(-2.0));
    ir.design.features[0].definition.fuzzy_tolerance = Some(FuzzyTolerance::Explicit(
        Dimension::Negated(id("parameter", "width")),
    ));
    let findings = design_findings(&ir);
    assert!(
        !findings.iter().any(|finding| matches!(
            finding.rule.as_str(),
            "design.dimension-binds-cached-value-does-not"
                | "design.dimension-binds-kind"
                | "design.dimension-negated-only-quantity-boolean"
        )),
        "{findings:#?}"
    );
}

#[test]
fn an_unset_parameter_has_no_value() {
    let mut ir = with_width();
    ir.design.parameters[0].definition = ParameterDefinition::Unset;
    assert_finding(&ir, "design.unset-parameter-states-value-none");
    ir.design.parameters[0].value = None;
    assert_no_design_finding(&ir);
}

#[test]
fn a_general_parameter_needs_its_definitions_rule_and_an_entry() {
    let mut ir = with_width();
    ir.design.parameters[0].tolerance = Some(Tolerance::General);
    assert_finding(&ir, "design.parameter-tolerance-general-states-no-general");

    let part_id = id::<ProductDefinitionId>("definition", "part");
    let part = ir
        .model
        .product_definitions
        .iter_mut()
        .find(|definition| definition.id == part_id)
        .expect("part");
    part.general_tolerance = Some(GeneralTolerance {
        linear: Some(LinearGeneral::Iso2768(LinearGeneralClass::Fine)),
        ..GeneralTolerance::new()
    });
    assert_no_design_finding(&ir);

    ir.design.parameters[0].value = Some(number(0.1));
    assert_finding(
        &ir,
        "design.parameter-tolerance-general-general-tolerance-states",
    );

    ir.design.parameters[0].value = Some(number(2.0));
    ir.design.parameters[0].decimals = Some(2);
    let part = ir
        .model
        .product_definitions
        .iter_mut()
        .find(|definition| definition.id == part_id)
        .expect("part");
    part.general_tolerance = Some(GeneralTolerance {
        linear: Some(LinearGeneral::ByDecimals(BTreeMap::from([(
            1,
            Deviations {
                lower: FiniteReal::new(-0.1).unwrap(),
                upper: FiniteReal::new(0.1).unwrap(),
            },
        )]))),
        angular: Some(AngularGeneral::Uniform(Deviations {
            lower: FiniteReal::new(0.1).unwrap(),
            upper: FiniteReal::new(0.1).unwrap(),
        })),
        ..GeneralTolerance::new()
    });
    assert_finding(
        &ir,
        "design.parameter-tolerance-general-general-tolerance-states",
    );
    assert_finding(&ir, "design.general-tolerance-lower-deviation-not-below");
    let part = ir
        .model
        .product_definitions
        .iter_mut()
        .find(|definition| definition.id == part_id)
        .expect("part");
    part.general_tolerance = Some(GeneralTolerance::new());
    assert_finding(&ir, "design.general-tolerance-states-neither-linear-nor");
}

fn symmetric(value: f64) -> Deviations {
    Deviations {
        lower: FiniteReal::new(-value).unwrap(),
        upper: FiniteReal::new(value).unwrap(),
    }
}

#[test]
fn a_general_tolerance_is_checked_without_a_design() {
    let with = |general| {
        let mut ir = document();
        ir.design = cadmpeg_ir::document::Design::default();
        ir.model.product_definitions[0].general_tolerance = Some(general);
        ir
    };
    let linear = |linear| GeneralTolerance {
        linear: Some(linear),
        ..GeneralTolerance::new()
    };
    assert_no_design_finding(&with(linear(LinearGeneral::ByDecimals(BTreeMap::from([
        (1, symmetric(0.1)),
    ])))));
    assert_finding(
        &with(GeneralTolerance::new()),
        "design.general-tolerance-states-neither-linear-nor",
    );
    assert_finding(
        &with(linear(LinearGeneral::ByDecimals(BTreeMap::new()))),
        "design.general-tolerance-decimals-rule-holds-no",
    );
    assert_finding(
        &with(linear(LinearGeneral::Uniform(symmetric(0.0)))),
        "design.general-tolerance-lower-deviation-not-below",
    );
}

fn assigning(mut ir: CadIr, key: &str, target: ParameterRef) -> CadIr {
    ir.design.programs.push(ParameterProgram::new(
        id("program", key),
        id("definition", "part"),
        ProgramBody::Neutral(vec![Statement::Assign {
            target,
            value: neutral("1[mm]", &[]),
        }]),
    ));
    ir
}

#[test]
fn one_program_assigns_a_parameter() {
    const FRAGMENT: &str = "design.program-assigns-definition-not-assigned-program";
    let mut ir = with_width();
    ir.design.parameters[0].definition = ParameterDefinition::Assigned(id("program", "first"));
    let ir = assigning(ir, "first", reference("width"));
    assert_no_finding(&ir, FRAGMENT);
    let ir = assigning(ir, "second", reference("width"));
    assert_finding(&ir, FRAGMENT);
}

#[test]
fn a_neutral_program_assigns_no_parameter_the_document_does_not_hold() {
    let (ir, external) = with_library();
    let ir = assigning(ir, "relations", external);
    assert_finding(&ir, "design.program-assigns-document-does-not-hold");
}

#[test]
fn fit_designations_are_capital_letters_and_a_grade() {
    let mut ir = with_width();
    ir.design.parameters[0].tolerance = Some(Tolerance::Fit {
        fit: LimitsAndFits::new(
            cadmpeg_core::text::NonBlankString::new("h").unwrap(),
            FitZone::Shaft,
            cadmpeg_core::text::NonBlankString::new("7").unwrap(),
        ),
        mate: None,
        deviations: None,
    });
    assert_finding(&ir, "design.parameter-designation-not-capital-letters-only");
}

#[test]
fn names_of_documents_and_external_parameters_need_storage() {
    let mut ir = with_width();
    let external = ParameterRef::new(RefTarget::External {
        definition: id("definition", "part"),
        name: NonBlankString::new("d0").unwrap(),
    });
    ir.design.parameters[0].definition = expression("$0", &[external]);
    assert_finding(
        &ir,
        "design.expression-references-parameter-name-no-external",
    );
    let mut ir = with_width();
    ir.design.configurations[1].overrides.definitions.insert(
        id("definition", "part"),
        DefinitionOverride {
            source_name: Some("part".to_owned()),
            part_number: Some(PartNumber::DocumentName),
            ..DefinitionOverride::default()
        },
    );
    assert_finding(&ir, "design.part-number-document-name-no-document");
}

#[test]
fn cached_values_agree_with_their_expressions() {
    let mut ir = with_width();
    ir.design.parameters[0].value = Some(number(3.0));
    assert_warning(
        &ir,
        "design.parameter-cached-value-disagrees-expression-value",
    );
    let mut ir = with_width();
    let mut double = parameter("double", LENGTH);
    double.definition = expression("$0 * 2", &[reference("width")]);
    double.value = Some(number(4.0));
    ir.design.parameters.push(double);
    assert_no_design_finding(&ir);
    ir.design.parameters[1].value = Some(number(4.5));
    assert_warning(
        &ir,
        "design.parameter-cached-value-disagrees-expression-value",
    );
    let mut ir = with_width();
    let mut count = parameter("count", ValueKind::Integer);
    count.definition = expression("7 / 2", &[]);
    ir.design.parameters.push(count);
    assert_warning(
        &ir,
        "design.integer-parameter-expression-evaluates-not-whole",
    );
}

fn with_turn(cached: f64, bound: bool) -> CadIr {
    let mut ir = with_width();
    let mut turn = parameter("turn", ValueKind::Quantity(Quantity::ANGLE));
    turn.definition = expression("270[deg]", &[]);
    turn.value = Some(number(cached));
    ir.design.parameters.push(turn);
    let mut curve = equation_curve("t * 10[mm]");
    if bound {
        let FeatureOperation::Curve(curve) = &mut curve else {
            panic!("unexpected branch")
        };
        let CurveDefinition::Equation { frame, .. } = &mut curve.definition else {
            panic!("unexpected branch")
        };
        frame.after.push(PostStep::Rotate {
            axis: FrameAxis::Z,
            angle: Dimension::Parameter(id("parameter", "turn")),
        });
    }
    ir.design.features[0].definition.operation = curve;
    ir
}

#[test]
fn a_rotation_cache_agrees_with_its_expression_to_within_a_whole_turn() {
    const FRAGMENT: &str = "design.parameter-cached-value-disagrees-expression-value";
    assert_no_finding(&with_turn(-FRAC_PI_2, true), FRAGMENT);
    assert_warning(&with_turn(-FRAC_PI_2, false), FRAGMENT);
    assert_warning(&with_turn(-FRAC_PI_2 + 0.1, true), FRAGMENT);
}

fn equation_curve(x: &str) -> FeatureOperation {
    let law = |text: &str| {
        Law::Expression(Expression::Neutral(Neutral(
            parse::<ParameterRef>(text, &[], &[]).unwrap(),
        )))
    };
    FeatureOperation::Curve(Box::new(CurveFeature::new(CurveDefinition::Equation {
        frame: Construction {
            inputs: Vec::new(),
            after: Vec::new(),
            solution: None,
            mode: None,
            resolved: None,
            resolved_in: BTreeMap::new(),
        },
        coordinates: EquationCoordinates::Cartesian {
            x: law(x),
            y: law("0[mm]"),
            z: law("0[mm]"),
        },
    })))
}

#[test]
fn law_expressions_type_check() {
    let mut ir = with_width();
    ir.design.features[0].definition.operation = equation_curve("t * 10[mm]");
    assert_no_finding(&ir, "design.expression-does-not-type-check");
    assert_no_finding(&ir, "design.expression-root-does-not-place-quantity");
    ir.design.features[0].definition.operation = equation_curve("t + 1[mm]");
    assert_finding(&ir, "design.expression-does-not-type-check");
    ir.design.features[0].definition.operation = equation_curve("t > 0.5");
    assert!(design_findings(&ir).iter().any(|finding| {
        finding.rule.as_str() == "design.expression-root-does-not-parameter-kind"
            && finding.message.contains("a law's value is a number")
    }));
    ir.design.features[0].definition.operation = equation_curve("t * 10[deg]");
    assert_finding(&ir, "design.expression-root-does-not-place-quantity");
    ir.design.features[0].definition.operation = equation_curve("bendangle * 1[mm]");
    assert!(design_findings(&ir).iter().any(|finding| {
        finding.rule.as_str() == "design.expression-does-not-type-check"
            && finding.message.contains("bend variable")
    }));
    ir.design.parameters[0].definition = expression("t * 1[mm]", &[]);
    ir.design.features[0].definition.operation = equation_curve("t * 10[mm]");
    assert!(design_findings(&ir).iter().any(|finding| {
        finding.rule.as_str() == "design.expression-does-not-type-check"
            && finding.message.contains("law parameter")
    }));
}

#[test]
fn law_expressions_in_feature_overrides_are_checked() {
    let mut ir = with_width();
    let mut overridden = ir.design.features[0].definition.clone();
    overridden.operation = equation_curve("t + 1[mm]");
    let feature_id = ir.design.features[0].id.clone();
    ir.design.configurations[0].overrides.features.insert(
        feature_id,
        cadmpeg_ir::design::configuration::FeatureStateOverride {
            definition: Some(overridden),
            ..cadmpeg_ir::design::configuration::FeatureStateOverride::new()
        },
    );
    assert_finding(&ir, "design.expression-does-not-type-check");
}

#[test]
fn a_through_path_resolves_from_the_referencing_scope() {
    use cadmpeg_ir::design::selection::{PathStep, StepRef};
    use cadmpeg_ir::products::Occurrence;
    const FRAGMENT: &str = "design.occurrence-path-step-not-occurrence-previous";
    let through = |first: &str| {
        let mut ir = with_width();
        let pin = id::<ProductDefinitionId>("definition", "pin");
        let mut definition = ProductDefinition::new(pin.clone(), Storage::Embedded);
        definition.occurrences.push(id("occurrence", "nested"));
        ir.model.product_definitions.push(definition);
        ir.model
            .product_definitions
            .sort_by(|left, right| left.id.cmp(&right.id));
        let part = id::<ProductDefinitionId>("definition", "part");
        ir.model
            .product_definitions
            .iter_mut()
            .find(|definition| definition.id == part)
            .unwrap()
            .occurrences
            .push(id("occurrence", "a"));
        ir.model.occurrences = vec![
            Occurrence::new(id("occurrence", "a"), pin.clone(), None),
            Occurrence::new(id("occurrence", "nested"), pin.clone(), None),
        ];
        let mut bolt = parameter("bolt", LENGTH);
        bolt.scope = pin;
        ir.design.parameters.push(bolt);
        let reference = ParameterRef {
            through: Some(OccurrencePath(vec![PathStep::new(StepRef::Occurrence(
                id("occurrence", first),
            ))])),
            ..ParameterRef::new(RefTarget::Parameter(id("parameter", "bolt")))
        };
        ir.design.parameters[0].definition = expression("$0", &[reference]);
        ir.design
            .parameters
            .sort_by(|left, right| left.id.cmp(&right.id));
        ir
    };
    let found = |ir: &CadIr| {
        design_findings(ir)
            .into_iter()
            .any(|finding| finding.rule.as_str() == FRAGMENT)
    };
    assert!(!found(&through("a")));
    assert_finding(&through("nested"), FRAGMENT);
}

/// §5.12: a parameter that states no kind states its source's number, and no
/// neutral tree or unit, and no tree reads it.
#[test]
fn a_parameter_of_no_kind_states_a_number_and_a_source_expression() {
    let mut ir = with_width();
    let width = &mut ir.design.parameters[0];
    width.kind = None;
    width.definition = ParameterDefinition::Expression(Expression::Source {
        dialect: ExpressionDialect::Creo,
        tokens: vec![ExpressionToken::Text("2 + a".into())],
        unplaced: Vec::new(),
    });
    assert_no_design_finding(&ir);

    ir.design.parameters[0].value = Some(ParameterValue::Text("2".into()));
    assert_finding(&ir, "design.parameter-value-does-not-follow-kind");
    ir.design.parameters[0].value = Some(number(2.0));

    ir.design.parameters[0].unit = Some(Unit::from(UnitSymbol::Mm));
    assert_finding(&ir, "design.parameter-states-unit-kind-no-quantity");
    ir.design.parameters[0].unit = None;

    let mut reader = parameter("reader", LENGTH);
    reader.definition = expression("$0", &[reference("width")]);
    ir.design.parameters.insert(0, reader);
    assert!(design_findings(&ir).iter().any(|finding| {
        finding.rule.as_str() == "design.expression-does-not-type-check"
            && finding.message.contains("states no kind")
    }));
    ir.design.parameters.remove(0);

    ir.design.parameters[0].definition = expression("2", &[]);
    assert_finding(&ir, "design.parameter-no-kind-expression-source");
}

fn with_library() -> (CadIr, ParameterRef) {
    let mut ir = with_width();
    let library = id::<ProductDefinitionId>("definition", "lib");
    ir.model.product_definitions.push(ProductDefinition::new(
        library.clone(),
        Storage::External(ExternalDocument::default()),
    ));
    ir.model
        .product_definitions
        .sort_by(|left, right| left.id.cmp(&right.id));
    let reference = ParameterRef::new(RefTarget::External {
        definition: library,
        name: NonBlankString::new("size").unwrap(),
    });
    (ir, reference)
}

const EXTERNAL_PLACE: &str = "design.external-reference-not-whole-tree-expression";

#[test]
fn an_external_reference_is_the_whole_tree_of_a_parameter_value() {
    let (mut ir, reference) = with_library();
    ir.design.parameters[0].definition = expression("$0", std::slice::from_ref(&reference));
    assert!(design_findings(&ir)
        .iter()
        .all(|finding| finding.rule.as_str() != EXTERNAL_PLACE));
    ir.design.parameters[0].definition = expression("$0 + 1[mm]", &[reference]);
    assert_finding(&ir, EXTERNAL_PLACE);
}

#[test]
fn parameters_naming_one_external_parameter_have_one_kind() {
    const FRAGMENT: &str = "design.external-reference-parameters-one-kind";
    let (mut ir, reference) = with_library();
    ir.design.parameters[0].definition = expression("$0", std::slice::from_ref(&reference));
    let mut depth = parameter("depth", LENGTH);
    depth.definition = expression("$0", std::slice::from_ref(&reference));
    ir.design.parameters.insert(0, depth);
    assert!(design_findings(&ir)
        .iter()
        .all(|finding| finding.rule.as_str() != FRAGMENT));
    ir.design.parameters[0].kind = Some(ValueKind::Quantity(Quantity::ANGLE));
    assert_finding(&ir, FRAGMENT);
}

fn bend_rule(yields: BendQuantity, value: &str) -> SheetMetalRule {
    SheetMetalRule {
        allowance: Some(BendAllowance::Equations(BendEquations {
            ranges: vec![AngleRange {
                from: Angle::new(0.0).unwrap(),
                from_inclusive: true,
                to: Angle::new(3.0).unwrap(),
                to_inclusive: true,
                value: Expression::Neutral(neutral(value, &[])),
            }],
            ..BendEquations::new(yields, BendTableAngle::Deflection)
        })),
        ..SheetMetalRule::new(
            id("sheet-metal-rule", "gauge"),
            id("definition", "part"),
            BendSpec::new(),
        )
    }
}

#[test]
fn a_bend_equation_value_has_the_quantity_its_rule_yields() {
    let with_rule = |yields, value| {
        let mut ir = with_width();
        ir.design.sheet_metal_rules.push(bend_rule(yields, value));
        ir
    };
    let mismatch = "design.expression-root-does-not-place-quantity";
    let compensation = || BendQuantity::Compensation { flanges: None };
    let assert_no_expr = |ir: &CadIr| {
        assert_no_finding(ir, "design.expression-does-not-type-check");
        assert_no_finding(ir, mismatch);
    };
    assert_no_expr(&with_rule(compensation(), "2 * bendthickness"));
    assert_finding(&with_rule(compensation(), "bendangle"), mismatch);
    assert_no_expr(&with_rule(BendQuantity::KFactor, "0.44"));
    assert_finding(&with_rule(BendQuantity::KFactor, "bendradius"), mismatch);
    assert_no_expr(&with_rule(
        BendQuantity::Native(NonBlankString::new("test:quantity").unwrap()),
        "bendangle",
    ));
}

#[test]
fn a_sheet_metal_rule_expression_checks_its_occurrence_path_scope() {
    use cadmpeg_ir::design::selection::{OccurrencePath, PathStep, StepRef};
    use cadmpeg_ir::products::Occurrence;
    let mut ir = with_width();
    let other = id::<ProductDefinitionId>("definition", "other");
    let mut definition = ProductDefinition::new(other.clone(), Storage::Embedded);
    definition.occurrences.push(id("occurrence", "nested"));
    ir.model.product_definitions.push(definition);
    ir.model
        .product_definitions
        .sort_by(|left, right| left.id.cmp(&right.id));
    ir.model.occurrences.push(Occurrence::new(
        id("occurrence", "nested"),
        other.clone(),
        None,
    ));
    let mut bolt = parameter("bolt", LENGTH);
    bolt.scope = other;
    ir.design.parameters.push(bolt);
    ir.design
        .parameters
        .sort_by(|left, right| left.id.cmp(&right.id));
    let reference = ParameterRef {
        through: Some(OccurrencePath(vec![PathStep::new(StepRef::Occurrence(
            id("occurrence", "nested"),
        ))])),
        ..ParameterRef::new(RefTarget::Parameter(id("parameter", "bolt")))
    };
    let mut rule = bend_rule(BendQuantity::KFactor, "0.44");
    if let Some(BendAllowance::Equations(equations)) = &mut rule.allowance {
        equations.ranges[0].value = Expression::Neutral(neutral("$0 / 1[mm]", &[reference]));
    }
    ir.design.sheet_metal_rules.push(rule);
    assert_finding(&ir, "design.occurrence-path-step-not-occurrence-previous");
}

#[test]
fn a_process_source_expression_rejects_repeated_unplaced_references() {
    use cadmpeg_ir::design::dimension::ParamRef;
    use cadmpeg_ir::process::groups::{ProcessDefinition, ProcessOwner, ProcessParameter};
    let mut ir = with_width();
    let target = ParamRef::Design(reference("width"));
    let mut p = ProcessParameter::new(
        id("process-parameter", "p"),
        ProcessOwner::Setup(id("setup", "1")),
        NonBlankString::new("p").unwrap(),
        ProcessDefinition::Expression(Expression::Source {
            dialect: ExpressionDialect::Fusion,
            tokens: vec![ExpressionToken::Reference(target.clone())],
            unplaced: vec![target],
        }),
    );
    p.kind = Some(LENGTH);
    ir.process.parameters.push(p);
    assert_finding(&ir, "design.source-expression-repeats-unplaced-reference");
}
