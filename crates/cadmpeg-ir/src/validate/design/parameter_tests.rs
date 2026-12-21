// SPDX-License-Identifier: Apache-2.0
//! The parameter, expression, program, dimension, tolerance, and cache rules
//! of part 10 on variations of the fixture document.

use std::collections::BTreeMap;
use std::f64::consts::FRAC_PI_2;

use cadmpeg_core::text::NonBlankString;

use crate::design::configuration::{DefinitionOverride, PartNumber};
use crate::design::construction::{Construction, FrameAxis, PostStep};
use crate::design::dimension::{Dimension, ParameterRef, RefTarget};
use crate::design::expr::{
    parse, Expression, ExpressionDialect, ExpressionToken, Measure, MeasureKind, MeasureTarget,
    Neutral,
};
use crate::design::feature::{FeatureOperation, FuzzyTolerance};
use crate::design::ops::shared::{Law, Limit, Span};
use crate::design::ops::sheet_metal::{
    AngleRange, BendAllowance, BendEquations, BendQuantity, BendSpec, BendTableAngle,
    SheetMetalRule,
};
use crate::design::ops::sketch::{SketchConstraint, SketchRelation};
use crate::design::ops::surface::{CurveDefinition, CurveFeature, EquationCoordinates};
use crate::design::ops::swept::Extrude;
use crate::design::options::SolidOutput;
use crate::design::parameter::{
    Deviations, ParameterDefinition, ParameterOwner, ParameterValue, Tolerance,
};
use crate::design::program::{ParameterProgram, ProgramBody, Statement};
use crate::design::selection::{Anchor, OccurrencePath, Picks, Selection};
use crate::design::spreadsheet::Spreadsheet;
use crate::design::units::{Quantity, Unit, UnitFactor, UnitSymbol, ValueKind};
use crate::document::CadIr;
use crate::ids::ProductDefinitionId;
use crate::pmi::{FitZone, LimitsAndFits};
use crate::products::{
    AngularGeneral, ExternalDocument, GeneralTolerance, LinearGeneral, LinearGeneralClass,
    ProductDefinition, Storage,
};
use crate::report::Severity;
use crate::scalar::{Angle, FiniteReal, Length};
use crate::validate::design::fixture::{
    assert_finding, assert_no_design_finding, design_findings, document, feature, id, parameter,
    unresolved,
};

const LENGTH: ValueKind = ValueKind::Quantity(Quantity::LENGTH);

fn reference(key: &str) -> ParameterRef {
    ParameterRef {
        target: RefTarget::Parameter(id("parameter", key)),
        through: None,
    }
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

/// The fixture with one literal length parameter, `width`, of 2 mm.
fn with_width() -> CadIr {
    let mut ir = document();
    let mut width = parameter("width", LENGTH);
    width.definition = expression("2[mm]", &[]);
    width.value = Some(number(2.0));
    ir.design.parameters.push(width);
    ir
}

#[track_caller]
fn assert_warning(ir: &CadIr, fragment: &str) {
    let findings = design_findings(ir);
    assert!(
        findings
            .iter()
            .any(|finding| finding.severity == Severity::Warning
                && finding.message.contains(fragment)),
        "no design warning containing {fragment:?} in {findings:#?}"
    );
}

#[test]
fn a_literal_parameter_breaks_no_rule() {
    assert_no_design_finding(&with_width());
}

#[test]
fn names_are_unique_per_scope_and_owner() {
    let mut ir = with_width();
    let mut again = ir.design.parameters[0].clone();
    again.id = id("parameter", "again");
    ir.design.parameters.push(again.clone());
    assert_finding(
        &ir,
        "parameters of the scope with no owner are named \"width\"",
    );
    again.owner = Some(ParameterOwner::Feature(feature("extrude")));
    ir.design.parameters[1] = again;
    assert_no_design_finding(&ir);
    ir.design.parameters[1].name = None;
    assert_finding(&ir, "states no name but is no spreadsheet cell's parameter");
}

#[test]
fn positions_are_distinct_per_scope_and_owner() {
    let mut ir = with_width();
    ir.design.parameters[0].position = Some(0);
    let mut again = ir.design.parameters[0].clone();
    again.id = id("parameter", "again");
    again.name = NonBlankString::new("again".to_owned());
    ir.design.parameters.push(again);
    assert_finding(
        &ir,
        "2 parameters of the scope with no owner state position 0",
    );
    ir.design.parameters[1].position = Some(1);
    assert_no_design_finding(&ir);
    ir.design.parameters[1].position = Some(0);
    ir.design.parameters[1].owner = Some(ParameterOwner::Feature(feature("extrude")));
    assert_no_design_finding(&ir);
}

#[test]
fn a_cell_parameter_states_no_position() {
    use crate::design::spreadsheet::{CellAddress, SpreadsheetCell};
    let mut ir = with_width();
    let mut sheet = unresolved(
        "sheet",
        crate::design::feature::OperationFamily::Spreadsheet,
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
        findings.iter().any(|finding| finding
            .message
            .contains("spreadsheet cell parameter states a `position`")),
        "{findings:#?}"
    );
    assert_eq!(findings.len(), clean.len() + 1, "{findings:#?}");
}

#[test]
fn a_parameter_a_sketch_dimension_binds_needs_no_name() {
    let mut ir = with_width();
    ir.design.parameters[0].name = None;
    assert_finding(&ir, "states no name but is no spreadsheet cell's parameter");
    ir.design.sketch_constraints.push(SketchConstraint {
        id: id("sketch-constraint", "width"),
        sketch: id("sketch", "profile"),
        relation: SketchRelation::Weight {
            pole: id("sketch-entity", "pole"),
            value: Dimension::Parameter(id("parameter", "width")),
        },
        name: None,
        active: None,
        native_options: BTreeMap::new(),
        source_settings: BTreeMap::new(),
        native_ref: None,
    });
    let findings = design_findings(&ir);
    assert!(
        !findings
            .iter()
            .any(|finding| finding.message.contains("states no name")),
        "{findings:#?}"
    );
}

#[test]
fn owners_belong_to_the_scope() {
    let mut ir = with_width();
    ir.design.parameters[0].owner = Some(ParameterOwner::Feature(feature("missing")));
    assert_finding(&ir, "is no feature of the design");
    ir.design.parameters[0].owner = Some(ParameterOwner::Container(id("container", "timeline")));
    assert_no_design_finding(&ir);
    ir.design.parameters[0].owner = Some(ParameterOwner::Attribute(id("attribute", "missing")));
    assert_finding(
        &ir,
        "is no model attribute with a value naming the parameter",
    );
}

#[test]
fn values_and_units_follow_the_kind() {
    let mut ir = with_width();
    ir.design.parameters[0].value = Some(ParameterValue::Boolean(true));
    assert_finding(&ir, "does not follow its kind");
    let mut ir = with_width();
    ir.design.parameters[0].unit = Some(Unit(vec![UnitFactor {
        symbol: UnitSymbol::Deg,
        power: 1.try_into().unwrap(),
    }]));
    assert_finding(&ir, "parameter's unit has the quantity");
    ir.design.parameters[0].unit = Some(Unit(vec![UnitFactor {
        symbol: UnitSymbol::In,
        power: 1.try_into().unwrap(),
    }]));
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
        "spreadsheet is named by no feature's spreadsheet operation",
    );
    let mut ir = with_width();
    let mut cells = unresolved(
        "cells",
        crate::design::feature::OperationFamily::Spreadsheet,
    );
    cells.definition.operation = FeatureOperation::Spreadsheet(id("spreadsheet", "missing"));
    ir.design.features.push(cells);
    assert_finding(&ir, "is no spreadsheet of the design");
}

#[test]
fn expressions_type_check_and_resolve() {
    let mut ir = with_width();
    ir.design.parameters[0].definition = expression("1[mm] + 1[deg]", &[]);
    assert_finding(&ir, "expression does not type-check");
    ir.design.parameters[0].definition = expression("$0 * 2", &[reference("missing")]);
    assert_finding(&ir, "which is no parameter of the design");
    ir.design.parameters[0].definition = ParameterDefinition::Expression(Expression::Source {
        dialect: ExpressionDialect::Fusion,
        tokens: vec![ExpressionToken::Reference(reference("width"))],
        unplaced: Vec::new(),
    });
    assert_finding(&ir, "source expression holds no text token");
    ir.design.parameters[0].definition = ParameterDefinition::Expression(Expression::Source {
        dialect: ExpressionDialect::Fusion,
        tokens: Vec::new(),
        unplaced: Vec::new(),
    });
    assert_no_finding_containing(&ir, "source expression");
    let unplaced = |tokens, unplaced| {
        ParameterDefinition::Expression(Expression::Source {
            dialect: ExpressionDialect::Creo,
            tokens,
            unplaced,
        })
    };
    let text = || ExpressionToken::Text("2".to_owned());
    ir.design.parameters[0].definition = unplaced(vec![text()], vec![reference("missing")]);
    assert_finding(&ir, "which is no parameter of the design");
    for repeated in [
        unplaced(vec![text()], vec![reference("width"), reference("width")]),
        unplaced(
            vec![text(), ExpressionToken::Reference(reference("width"))],
            vec![reference("width")],
        ),
    ] {
        ir.design.parameters[0].definition = repeated;
        assert_finding(&ir, "states an unplaced reference twice");
    }
    let mut ir = with_width();
    let mut flag = parameter("flag", ValueKind::Boolean);
    flag.definition = expression("$0", &[reference("width")]);
    ir.design.parameters.push(flag);
    assert_finding(&ir, "expression's root does not have the parameter's kind");
}

#[test]
fn measures_are_anchored_and_sized() {
    let mut ir = with_width();
    let measure = Measure {
        kind: MeasureKind::Distance,
        of: MeasureTarget::Selection(Selection {
            at: Anchor::Input,
            picks: Picks::Unread,
            native: None,
        }),
        cached: None,
    };
    ir.design.parameters[0].definition = ParameterDefinition::Expression(Expression::Neutral(
        Neutral(parse("@0", &[], &[measure]).unwrap()),
    ));
    assert_finding(
        &ir,
        "anchored `input` outside a feature-owned parameter's expression",
    );
    ir.design.parameters[0].owner = Some(ParameterOwner::Feature(feature("extrude")));
    assert_no_design_finding(&ir);
}

#[test]
fn reference_cycles_are_warnings() {
    let mut ir = with_width();
    ir.design.parameters[0].definition = expression("$0 + 1[mm]", &[reference("width")]);
    ir.design.parameters[0].value = None;
    assert_warning(&ir, "reference each other in a cycle");
    assert!(design_findings(&ir)
        .iter()
        .all(|finding| finding.severity == Severity::Warning));
}

#[test]
fn dimensions_bind_parameters_of_their_scope() {
    let mut ir = with_width();
    ir.design.features[0].suppressed = Some(Dimension::Parameter(id("parameter", "missing")));
    assert_finding(
        &ir,
        "a dimension binds test:design:parameter#missing, which is no parameter",
    );
    let mut ir = with_width();
    let mut flag = parameter("flag", ValueKind::Boolean);
    flag.scope = id("definition", "other");
    flag.definition = expression("false", &[]);
    ir.design.parameters.push(flag);
    ir.design.features[0].suppressed = Some(Dimension::Parameter(id("parameter", "flag")));
    assert_finding(&ir, "not of its owner's scope");
}

#[test]
fn driven_parameters_are_bound() {
    let mut ir = with_width();
    ir.design.parameters.push(parameter("measured", LENGTH));
    assert_warning(&ir, "driven parameter is bound by no dimension");
    ir.design.sketch_constraints.push(SketchConstraint {
        id: id("sketch-constraint", "measured"),
        sketch: id("sketch", "profile"),
        relation: SketchRelation::Weight {
            pole: id("sketch-entity", "pole"),
            value: Dimension::Negated(id("parameter", "measured")),
        },
        name: None,
        active: None,
        native_options: BTreeMap::new(),
        source_settings: BTreeMap::new(),
        native_ref: None,
    });
    let findings = design_findings(&ir);
    assert!(
        !findings
            .iter()
            .any(|finding| finding.message.contains("bound by no dimension")),
        "{findings:#?}"
    );
    assert_finding(&ir, "binds test:design:parameter#measured, whose kind is");
}

/// `with_width`, a Boolean parameter `flag`, and the fixture's extrude made
/// an extrude whose depth is `depth`.
fn extruding(depth: Dimension<Length>) -> CadIr {
    let mut ir = with_width();
    let mut flag = parameter("flag", ValueKind::Boolean);
    flag.definition = expression("false", &[]);
    flag.value = Some(ParameterValue::Boolean(false));
    ir.design.parameters.push(flag);
    ir.design.features[0].definition.operation = FeatureOperation::Extrude(Box::new(Extrude {
        profile: Selection {
            at: Anchor::Input,
            picks: Picks::Unread,
            native: None,
        },
        loops: None,
        direction: None,
        origin: None,
        span: Some(Span::Between {
            start: Box::new(Limit::AtOrigin),
            end: Box::new(Limit::Amount(depth)),
        }),
        draft: None,
        fit: None,
        outside: None,
        sheet_cut: None,
        output: SolidOutput {
            body: None,
            boolean: None,
        },
        native_options: BTreeMap::new(),
        source_settings: BTreeMap::new(),
    }));
    ir
}

#[test]
fn a_feature_dimension_binds_a_parameter_of_its_value_type() {
    let ir = extruding(Dimension::Parameter(id("parameter", "flag")));
    assert_finding(
        &ir,
        "a length dimension binds test:design:parameter#flag, whose kind is Boolean",
    );
    let mut ir = with_width();
    ir.design.features[0].definition.fuzzy_tolerance = Some(FuzzyTolerance::Explicit(
        Dimension::Negated(id("parameter", "width")),
    ));
    assert_warning(
        &ir,
        "a positive length dimension binds test:design:parameter#width, whose cached value",
    );
    let mut ir = with_width();
    ir.design.parameters[0].definition = expression("-2[mm]", &[]);
    ir.design.parameters[0].value = Some(number(-2.0));
    ir.design.features[0].definition.fuzzy_tolerance = Some(FuzzyTolerance::Explicit(
        Dimension::Parameter(id("parameter", "width")),
    ));
    assert_warning(
        &ir,
        "a positive length dimension binds test:design:parameter#width, whose cached value",
    );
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
        !findings
            .iter()
            .any(|finding| finding.message.contains("width")),
        "{findings:#?}"
    );
}

#[test]
fn feature_dimensions_of_their_parameters_value_type_break_no_rule() {
    let mut ir = with_width();
    ir.design.features[0].definition.fuzzy_tolerance = Some(FuzzyTolerance::Explicit(
        Dimension::Parameter(id("parameter", "width")),
    ));
    assert_no_design_finding(&ir);
    let ir = extruding(Dimension::Negated(id("parameter", "width")));
    let findings = design_findings(&ir);
    assert!(
        !findings
            .iter()
            .any(|finding| finding.message.contains("dimension")),
        "{findings:#?}"
    );
}

#[test]
fn an_unset_parameter_has_no_value() {
    let mut ir = with_width();
    ir.design.parameters[0].definition = ParameterDefinition::Unset;
    assert_finding(&ir, "an `Unset` parameter states a `value`");
    ir.design.parameters[0].value = None;
    assert_no_design_finding(&ir);
}

#[test]
fn a_general_parameter_needs_its_definitions_rule_and_an_entry() {
    let mut ir = with_width();
    ir.design.parameters[0].tolerance = Some(Tolerance::General);
    assert_finding(&ir, "states no general tolerance rule for its quantity");

    let part_id = id::<ProductDefinitionId>("definition", "part");
    let part = ir
        .model
        .product_definitions
        .iter_mut()
        .find(|definition| definition.id == part_id)
        .expect("part");
    part.general_tolerance = Some(GeneralTolerance {
        linear: Some(LinearGeneral::Iso2768(LinearGeneralClass::Fine)),
        angular: None,
    });
    assert_no_design_finding(&ir);

    ir.design.parameters[0].value = Some(number(0.1));
    assert_finding(&ir, "states no entry for it");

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
    });
    assert_finding(&ir, "states no entry for it");
    assert_finding(&ir, "is not below its upper deviation");
    let part = ir
        .model
        .product_definitions
        .iter_mut()
        .find(|definition| definition.id == part_id)
        .expect("part");
    part.general_tolerance = Some(GeneralTolerance {
        linear: None,
        angular: None,
    });
    assert_finding(&ir, "states neither a linear nor an angular rule");
}

fn symmetric(value: f64) -> Deviations {
    Deviations {
        lower: FiniteReal::new(-value).unwrap(),
        upper: FiniteReal::new(value).unwrap(),
    }
}

/// The rules on a definition's own general tolerance hold for a document
/// whose design holds no record.
#[test]
fn a_general_tolerance_is_checked_without_a_design() {
    let with = |general| {
        let mut ir = document();
        ir.design = crate::document::Design::default();
        ir.model.product_definitions[0].general_tolerance = Some(general);
        ir
    };
    let linear = |linear| GeneralTolerance {
        linear: Some(linear),
        angular: None,
    };
    assert_no_design_finding(&with(linear(LinearGeneral::ByDecimals(BTreeMap::from([
        (1, symmetric(0.1)),
    ])))));
    assert_finding(
        &with(GeneralTolerance {
            linear: None,
            angular: None,
        }),
        "states neither a linear nor an angular rule",
    );
    assert_finding(
        &with(linear(LinearGeneral::ByDecimals(BTreeMap::new()))),
        "rule holds no entry",
    );
    assert_finding(
        &with(linear(LinearGeneral::Uniform(symmetric(0.0)))),
        "is not below its upper deviation",
    );
}

#[test]
fn a_general_parameter_under_decimals_states_a_key_the_rule_holds() {
    const FRAGMENT: &str = "states no entry for it";
    let mut ir = with_width();
    ir.design.parameters[0].tolerance = Some(Tolerance::General);
    ir.model.product_definitions[0].general_tolerance = Some(GeneralTolerance {
        linear: Some(LinearGeneral::ByDecimals(BTreeMap::from([(
            1,
            symmetric(0.1),
        )]))),
        angular: None,
    });
    for decimals in [None, Some(0)] {
        ir.design.parameters[0].decimals = decimals;
        assert_finding(&ir, FRAGMENT);
    }
    ir.design.parameters[0].decimals = Some(1);
    assert_no_design_finding(&ir);
}

/// The document of `target` with a program that assigns it 1 mm.
fn assigning(mut ir: CadIr, key: &str, target: ParameterRef) -> CadIr {
    ir.design.programs.push(ParameterProgram {
        id: id("program", key),
        scope: id("definition", "part"),
        owner: None,
        stage: None,
        name: None,
        body: ProgramBody::Neutral(vec![Statement::Assign {
            target,
            value: neutral("1[mm]", &[]),
        }]),
    });
    ir
}

#[test]
fn one_program_assigns_a_parameter() {
    const FRAGMENT: &str = "whose definition is not `assigned` by this program";
    let mut ir = with_width();
    ir.design.parameters[0].definition = ParameterDefinition::Assigned(id("program", "first"));
    let ir = assigning(ir, "first", reference("width"));
    assert_no_finding_containing(&ir, FRAGMENT);
    let ir = assigning(ir, "second", reference("width"));
    assert_finding(&ir, FRAGMENT);
}

#[test]
fn a_neutral_program_assigns_no_parameter_the_document_does_not_hold() {
    let (ir, external) = with_library();
    let ir = assigning(ir, "relations", external);
    assert_finding(
        &ir,
        "which the document does not hold; its body is `source`",
    );
}

#[test]
fn fit_designations_are_capital_letters_and_a_grade() {
    let mut ir = with_width();
    ir.design.parameters[0].tolerance = Some(Tolerance::Fit {
        fit: LimitsAndFits {
            form_variance: cadmpeg_core::text::NonBlankString::new("h").unwrap(),
            zone: FitZone::Shaft,
            grade: cadmpeg_core::text::NonBlankString::new("7").unwrap(),
            source: None,
        },
        mate: None,
        deviations: None,
    });
    assert_finding(&ir, "is not capital letters only");
}

#[test]
fn names_of_documents_and_external_parameters_need_storage() {
    let mut ir = with_width();
    let external = ParameterRef {
        target: RefTarget::External {
            definition: id("definition", "part"),
            name: NonBlankString::new("d0").unwrap(),
        },
        through: None,
    };
    ir.design.parameters[0].definition = expression("$0", &[external]);
    assert_finding(&ir, "is no external definition");
    let mut ir = with_width();
    ir.design.configurations[1].overrides.definitions.insert(
        id("definition", "part"),
        DefinitionOverride {
            source_name: Some("part".to_owned()),
            part_number: Some(PartNumber::DocumentName),
            ..DefinitionOverride::default()
        },
    );
    assert_finding(&ir, "but no document of its own stores it");
}

#[test]
fn cached_values_agree_with_their_expressions() {
    let mut ir = with_width();
    ir.design.parameters[0].value = Some(number(3.0));
    assert_warning(&ir, "disagrees with its expression's value");
    let mut ir = with_width();
    let mut double = parameter("double", LENGTH);
    double.definition = expression("$0 * 2", &[reference("width")]);
    double.value = Some(number(4.0));
    ir.design.parameters.push(double);
    assert_no_design_finding(&ir);
    ir.design.parameters[1].value = Some(number(4.5));
    assert_warning(&ir, "disagrees with its expression's value");
    let mut ir = with_width();
    let mut count = parameter("count", ValueKind::Integer);
    count.definition = expression("7 / 2", &[]);
    ir.design.parameters.push(count);
    assert_warning(&ir, "evaluates to 3.5, not a whole number");
}

#[track_caller]
fn assert_no_finding_containing(ir: &CadIr, fragment: &str) {
    let findings = design_findings(ir);
    assert!(
        !findings
            .iter()
            .any(|finding| finding.message.contains(fragment)),
        "a design finding contains {fragment:?}: {findings:#?}"
    );
}

/// `with_width` with the angle parameter `turn`, of expression 270° and of
/// cache `cached` radians, bound as the angle of a rotation step of an
/// equation curve's frame where `bound` is true.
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
    const FRAGMENT: &str = "disagrees with its expression's value";
    assert_no_finding_containing(&with_turn(-FRAC_PI_2, true), FRAGMENT);
    assert_warning(&with_turn(-FRAC_PI_2, false), FRAGMENT);
    assert_warning(&with_turn(-FRAC_PI_2 + 0.1, true), FRAGMENT);
}

fn equation_curve(x: &str) -> FeatureOperation {
    let law = |text: &str| {
        Law::Expression(Expression::Neutral(Neutral(
            parse::<ParameterRef>(text, &[], &[]).unwrap(),
        )))
    };
    FeatureOperation::Curve(Box::new(CurveFeature {
        definition: CurveDefinition::Equation {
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
        },
        native_options: BTreeMap::new(),
        source_settings: BTreeMap::new(),
    }))
}

#[test]
fn law_expressions_type_check() {
    let mut ir = with_width();
    ir.design.features[0].definition.operation = equation_curve("t * 10[mm]");
    assert_no_finding_containing(&ir, "expression");
    ir.design.features[0].definition.operation = equation_curve("t + 1[mm]");
    assert_finding(&ir, "expression does not type-check");
    ir.design.features[0].definition.operation = equation_curve("t > 0.5");
    assert_finding(&ir, "a law's value is a number");
    ir.design.features[0].definition.operation = equation_curve("t * 10[deg]");
    assert_finding(
        &ir,
        "expression's root does not have the quantity its place takes",
    );
    ir.design.features[0].definition.operation = equation_curve("bendangle * 1[mm]");
    assert_finding(&ir, "a bend variable occurs only in a bend allowance");
    ir.design.parameters[0].definition = expression("t * 1[mm]", &[]);
    ir.design.features[0].definition.operation = equation_curve("t * 10[mm]");
    assert_finding(&ir, "the law parameter occurs only in a law expression");
}

/// Part 10: a `through` path resolves from the referencing scope's
/// definition. The part places `pin` by occurrence `a`; `pin` places itself
/// again by occurrence `nested`, which the part does not own.
#[test]
fn a_through_path_resolves_from_the_referencing_scope() {
    use crate::design::selection::{PathStep, StepRef};
    use crate::products::Occurrence;
    const FRAGMENT: &str = "is not an occurrence of the previous step's prototype";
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
            target: RefTarget::Parameter(id("parameter", "bolt")),
            through: Some(OccurrencePath(vec![PathStep {
                occurrence: StepRef::Occurrence(id("occurrence", first)),
                configuration: None,
            }])),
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
            .any(|finding| finding.message.contains(FRAGMENT))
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
    assert_finding(&ir, "does not follow its kind None");
    ir.design.parameters[0].value = Some(number(2.0));

    ir.design.parameters[0].unit = Some(Unit(vec![UnitFactor {
        symbol: UnitSymbol::Mm,
        power: std::num::NonZeroI8::new(1).unwrap(),
    }]));
    assert_finding(&ir, "states a unit but its kind is no quantity");
    ir.design.parameters[0].unit = None;

    let mut reader = parameter("reader", LENGTH);
    reader.definition = expression("$0", &[reference("width")]);
    ir.design.parameters.insert(0, reader);
    assert_finding(&ir, "states no kind");
    ir.design.parameters.remove(0);

    ir.design.parameters[0].definition = expression("2", &[]);
    assert_finding(&ir, "parameter has no kind, so its expression is `source`");
}

/// The fixture with an `External` definition `lib`, and a reference to its
/// parameter `size`.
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
    let reference = ParameterRef {
        target: RefTarget::External {
            definition: library,
            name: NonBlankString::new("size").unwrap(),
        },
        through: None,
    };
    (ir, reference)
}

const EXTERNAL_PLACE: &str =
    "an External reference is not the whole tree of an expression that states a design parameter's value";

#[test]
fn an_external_reference_is_the_whole_tree_of_a_parameter_value() {
    let (mut ir, reference) = with_library();
    ir.design.parameters[0].definition = expression("$0", std::slice::from_ref(&reference));
    assert!(design_findings(&ir)
        .iter()
        .all(|finding| !finding.message.contains(EXTERNAL_PLACE)));
    ir.design.parameters[0].definition = expression("$0 + 1[mm]", &[reference]);
    assert_finding(&ir, EXTERNAL_PLACE);
}

#[test]
fn parameters_naming_one_external_parameter_have_one_kind() {
    const FRAGMENT: &str = "with another kind";
    let (mut ir, reference) = with_library();
    ir.design.parameters[0].definition = expression("$0", std::slice::from_ref(&reference));
    let mut depth = parameter("depth", LENGTH);
    depth.definition = expression("$0", std::slice::from_ref(&reference));
    ir.design.parameters.insert(0, depth);
    assert!(design_findings(&ir)
        .iter()
        .all(|finding| !finding.message.contains(FRAGMENT)));
    ir.design.parameters[0].kind = Some(ValueKind::Quantity(Quantity::ANGLE));
    assert_finding(&ir, FRAGMENT);
}

fn bend_rule(yields: BendQuantity, value: &str) -> SheetMetalRule {
    SheetMetalRule {
        id: id("sheet-metal-rule", "gauge"),
        scope: id("definition", "part"),
        name: None,
        thickness: None,
        bend: BendSpec {
            radius: None,
            radius_side: None,
            relief: None,
        },
        allowance: Some(BendAllowance::Equations(BendEquations {
            yields,
            angle: BendTableAngle::Deflection,
            ranges: vec![AngleRange {
                from: Angle::new(0.0).unwrap(),
                from_inclusive: true,
                to: Angle::new(3.0).unwrap(),
                to_inclusive: true,
                value: Expression::Neutral(neutral(value, &[])),
            }],
        })),
        native_options: BTreeMap::new(),
        source_settings: BTreeMap::new(),
        native_ref: None,
    }
}

#[test]
fn a_bend_equation_value_has_the_quantity_its_rule_yields() {
    let with_rule = |yields, value| {
        let mut ir = with_width();
        ir.design.sheet_metal_rules.push(bend_rule(yields, value));
        ir
    };
    let mismatch = "expression's root does not have the quantity its place takes";
    let compensation = || BendQuantity::Compensation { flanges: None };
    assert_no_finding_containing(
        &with_rule(compensation(), "2 * bendthickness"),
        "expression",
    );
    assert_finding(&with_rule(compensation(), "bendangle"), mismatch);
    assert_no_finding_containing(&with_rule(BendQuantity::KFactor, "0.44"), "expression");
    assert_finding(&with_rule(BendQuantity::KFactor, "bendradius"), mismatch);
    assert_no_finding_containing(
        &with_rule(
            BendQuantity::Native(NonBlankString::new("test:quantity").unwrap()),
            "bendangle",
        ),
        "expression",
    );
}
