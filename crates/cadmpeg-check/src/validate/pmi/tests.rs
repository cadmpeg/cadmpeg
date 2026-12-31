// SPDX-License-Identifier: Apache-2.0

use cadmpeg_ir::test_support::designation;
use std::num::NonZeroU32;

use cadmpeg_core::text::NonBlankString;

use crate::validate::validate_neutral;
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::ids::ParameterId;
use cadmpeg_ir::design::names::NativeName;
use cadmpeg_ir::design::parameter::{
    DesignParameter, Deviations, FitDeviations, LimitSide, Tolerance,
};
use cadmpeg_ir::design::parameter::{FitZone, LimitsAndFits};
use cadmpeg_ir::design::units::{Quantity, ValueKind};
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::drawings::{Drawing, DrawingDefinition, Sheet, Template};
use cadmpeg_ir::ids::CurveId;
use cadmpeg_ir::ids::DrawingId;
use cadmpeg_ir::ids::{PmiId, ProductDefinitionId};
use cadmpeg_ir::pmi::modifiers::ToleranceModifier;
use cadmpeg_ir::pmi::zones::{ToleranceProjection, ToleranceZone, ToleranceZoneForm};
use cadmpeg_ir::pmi::{
    AngleSelection, DimensionDisplay, DimensionModifier, GeometricToleranceKind, MeasuredAlong,
    MeasuredIn, Movable, Placement, PmiAnnotation, PmiDefinition, PmiDimension, PmiDimensionKind,
    PmiMagnitude, PmiQuantity, PmiTarget, PmiValue, Presentation, PresentationForm, ViewElementRef,
};
use cadmpeg_ir::references::InstanceTarget;
use cadmpeg_ir::report::check::{Check, Finding};
use cadmpeg_ir::report::Severity;
use cadmpeg_ir::scalar::FiniteReal;
use cadmpeg_ir::scalar::{FiniteVector, NonzeroVector};
use cadmpeg_ir::transform::Transform;

fn named(text: &str) -> NativeName {
    NativeName::text(
        cadmpeg_ir::codec_id!("test"),
        NonBlankString::new(text).expect("a name"),
    )
}

fn parameter_id(key: &str) -> ParameterId {
    ParameterId::mint(format!("test:design:parameter#{key}")).expect("valid identity")
}

fn design_parameter(key: &str, kind: ValueKind) -> DesignParameter {
    DesignParameter {
        scope: ProductDefinitionId::mint("test:model:definition#part").expect("valid identity"),
        ..cadmpeg_ir::test_support::design::parameter(key, kind)
    }
}

fn document(dimensions: impl IntoIterator<Item = PmiDimension>) -> CadIr {
    let mut ir = CadIr::empty();
    for (index, dimension) in dimensions.into_iter().enumerate() {
        ir.model.pmi.push(PmiAnnotation::new(
            PmiId::mint(format!("test:model:pmi#{index}")).expect("valid identity"),
            Vec::new(),
            PmiDefinition::Dimension(dimension),
        ));
    }
    ir
}

fn pmi_errors(ir: &mut CadIr) -> Vec<Finding> {
    ir.finalize();
    validate_neutral(ir)
        .expect("validate the neutral model")
        .findings
        .into_iter()
        .filter(|finding| finding.check == Check::Pmi && finding.severity == Severity::Error)
        .collect()
}

#[track_caller]
fn assert_no_pmi_errors(ir: &mut CadIr) {
    let findings = pmi_errors(ir);
    assert!(findings.is_empty(), "{findings:#?}");
}

#[track_caller]
fn assert_errors(ir: &mut CadIr, rule: &str, count: usize) {
    let findings = pmi_errors(ir);
    assert_eq!(
        findings
            .iter()
            .filter(|finding| finding.rule.as_str() == rule)
            .count(),
        count,
        "{rule:?} in {findings:#?}"
    );
    assert_eq!(findings.len(), count, "{findings:#?}");
}

fn real(value: f64) -> FiniteReal {
    FiniteReal::new(value).expect("finite value")
}

fn deviations(lower: f64, upper: f64) -> Deviations {
    Deviations {
        lower: real(lower),
        upper: real(upper),
    }
}

fn diameter(tolerance: Tolerance) -> PmiDimension {
    let mut dimension = PmiDimension::new(PmiDimensionKind::Diameter);
    dimension.nominal = Some(Dimension::Literal(
        PmiValue::new(10.0, PmiQuantity::Length).expect("finite length"),
    ));
    dimension.tolerance = Some(tolerance);
    dimension
}

fn fit(mate: Option<FitZone>, stored: Option<FitDeviations>) -> Tolerance {
    Tolerance::Fit {
        fit: designation("H", FitZone::Hole),
        mate: mate.map(|zone| designation("G", zone)),
        deviations: stored,
    }
}

#[test]
fn a_dimension_deviations_lower_lies_below_its_upper() {
    let mut ir = document([
        diameter(Tolerance::Deviations(deviations(-0.1, 0.2))),
        diameter(Tolerance::Deviations(deviations(0.0, 0.015))),
        diameter(fit(
            None,
            Some(FitDeviations::Unchecked(deviations(0.0, 0.015))),
        )),
        diameter(Tolerance::Basic),
        diameter(Tolerance::SingleLimit(LimitSide::Maximum)),
    ]);
    assert_no_pmi_errors(&mut ir);

    let mut ir = document([
        diameter(Tolerance::Deviations(deviations(0.2, -0.1))),
        diameter(Tolerance::Deviations(deviations(0.05, 0.05))),
        diameter(fit(None, Some(FitDeviations::Cell(deviations(0.015, 0.0))))),
        diameter(fit(None, Some(FitDeviations::Own(deviations(0.0, 0.0))))),
        diameter(fit(
            None,
            Some(FitDeviations::Unchecked(deviations(0.0, -0.01))),
        )),
    ]);
    assert_errors(&mut ir, "pmi.dimension-lower-deviation-not-below-upper", 5);
}

#[test]
fn a_dimension_fit_and_its_mate_state_the_other_zone() {
    let mut ir = document([
        diameter(fit(Some(FitZone::Shaft), None)),
        diameter(fit(None, None)),
    ]);
    assert_no_pmi_errors(&mut ir);

    let mut ir = document([
        diameter(fit(Some(FitZone::Hole), None)),
        diameter(Tolerance::Fit {
            fit: designation("H", FitZone::Shaft),
            mate: Some(designation("G", FitZone::Shaft)),
            deviations: None,
        }),
    ]);
    assert_errors(&mut ir, "pmi.dimension-fit-mate-state-same-zone", 2);
}

fn bound(kind: PmiDimensionKind, nominal: Dimension<PmiValue>) -> PmiDimension {
    let mut dimension = PmiDimension::new(kind);
    dimension.nominal = Some(nominal);
    dimension
}

fn bound_document(
    parameters: impl IntoIterator<Item = (&'static str, ValueKind)>,
    dimensions: impl IntoIterator<Item = PmiDimension>,
) -> CadIr {
    let mut ir = document(dimensions);
    ir.design.parameters.extend(
        parameters
            .into_iter()
            .map(|(key, kind)| design_parameter(key, kind)),
    );
    ir
}

#[test]
fn a_bound_nominal_takes_its_parameter_kind_as_its_quantity() {
    let length = || Dimension::Parameter(parameter_id("length"));
    let angle = || Dimension::Parameter(parameter_id("angle"));
    let ratio = || Dimension::Parameter(parameter_id("ratio"));
    let parameters = [
        ("angle", ValueKind::Quantity(Quantity::ANGLE)),
        ("length", ValueKind::Quantity(Quantity::LENGTH)),
        ("ratio", ValueKind::Quantity(Quantity::REAL)),
    ];
    let mut ir = bound_document(
        parameters.clone(),
        [
            bound(PmiDimensionKind::Size, length()),
            bound(
                PmiDimensionKind::Radius,
                Dimension::Negated(parameter_id("length")),
            ),
            bound(PmiDimensionKind::Angular, angle()),
            bound(PmiDimensionKind::Native(named("slope")), ratio()),
            bound(PmiDimensionKind::Native(named("taper")), angle()),
            bound(PmiDimensionKind::Native(named("offset")), length()),
        ],
    );
    assert_no_pmi_errors(&mut ir);

    let mut ir = bound_document(
        parameters,
        [
            bound(PmiDimensionKind::Angular, length()),
            bound(PmiDimensionKind::Size, angle()),
            bound(
                PmiDimensionKind::CurveLength { path: Vec::new() },
                Dimension::Negated(parameter_id("ratio")),
            ),
        ],
    );
    assert_errors(
        &mut ir,
        "pmi.dimension-nominal-binds-kind-disagrees-dimension",
        3,
    );
}

#[test]
fn a_bound_nominal_binds_a_length_angle_or_dimensionless_parameter() {
    let other = |key: &str| {
        bound(
            PmiDimensionKind::Native(named("count")),
            Dimension::Parameter(parameter_id(key)),
        )
    };
    let mut ir = bound_document(
        [("area", ValueKind::Quantity(Quantity::AREA))],
        [other("area")],
    );
    assert_no_pmi_errors(&mut ir);
    let mut ir = bound_document(
        [("area", ValueKind::Quantity(Quantity::AREA))],
        [bound(
            PmiDimensionKind::Size,
            Dimension::Parameter(parameter_id("area")),
        )],
    );
    assert_errors(
        &mut ir,
        "pmi.dimension-nominal-binds-kind-disagrees-dimension",
        1,
    );

    let mut ir = bound_document(
        [
            ("flag", ValueKind::Boolean),
            ("label", ValueKind::Text),
            ("quantity", ValueKind::Integer),
        ],
        [other("flag"), other("label"), other("quantity")],
    );
    assert_errors(&mut ir, "pmi.dimension-nominal-binds-kind-no-length", 3);

    let mut ir = bound_document(
        [(
            "native",
            ValueKind::Native(NonBlankString::new("test:kind").expect("nonblank kind")),
        )],
        [bound(
            PmiDimensionKind::Size,
            Dimension::Parameter(parameter_id("native")),
        )],
    );
    assert_no_pmi_errors(&mut ir);
}

fn literal(value: f64, quantity: PmiQuantity) -> Dimension<PmiValue> {
    Dimension::Literal(PmiValue::new(value, quantity).expect("finite value"))
}

fn stating(
    kind: PmiDimensionKind,
    nominal: Option<Dimension<PmiValue>>,
    tolerance: Option<Tolerance>,
    decimals: Option<u8>,
) -> PmiDimension {
    let mut dimension = PmiDimension::new(kind);
    dimension.nominal = nominal;
    dimension.tolerance = tolerance;
    dimension.decimals = decimals;
    dimension
}

#[test]
fn a_dimension_tolerance_goes_with_a_length_or_angle_and_a_fit_with_a_length() {
    let other = |quantity| Some(literal(0.5, quantity));
    let mut ir = document([
        stating(
            PmiDimensionKind::Angular,
            None,
            Some(Tolerance::Deviations(deviations(-0.1, 0.1))),
            None,
        ),
        stating(
            PmiDimensionKind::Diameter,
            None,
            Some(fit(None, None)),
            None,
        ),
        stating(
            PmiDimensionKind::Native(named("slope")),
            None,
            Some(Tolerance::Deviations(deviations(-0.1, 0.1))),
            None,
        ),
        stating(
            PmiDimensionKind::Area {
                holes_excluded: None,
            },
            None,
            Some(Tolerance::Deviations(deviations(-0.1, 0.1))),
            None,
        ),
    ]);
    assert_no_pmi_errors(&mut ir);

    let mut ir = document([stating(
        PmiDimensionKind::Area {
            holes_excluded: Some(true),
        },
        None,
        Some(fit(None, None)),
        None,
    )]);
    assert_errors(&mut ir, "pmi.dimension-states-fit-quantity-no-length", 1);

    let mut ir = document([
        stating(
            PmiDimensionKind::Native(named("slope")),
            other(PmiQuantity::Ratio),
            Some(Tolerance::Deviations(deviations(-0.1, 0.1))),
            None,
        ),
        stating(PmiDimensionKind::Angular, None, Some(fit(None, None)), None),
    ]);
    let findings = pmi_errors(&mut ir);
    assert!(
        findings
            .iter()
            .any(|finding| finding.rule.as_str()
                == "pmi.dimension-states-tolerance-quantity-no-length"),
        "{findings:#?}"
    );
    assert!(
        findings
            .iter()
            .any(|finding| finding.rule.as_str() == "pmi.dimension-states-fit-quantity-no-length"),
        "{findings:#?}"
    );
}

#[test]
fn a_dimension_fit_designation_is_capital_letters_and_a_grade() {
    let mut ir = document([stating(
        PmiDimensionKind::Diameter,
        None,
        Some(Tolerance::Fit {
            fit: LimitsAndFits::new(
                cadmpeg_core::text::NonBlankString::new("h").unwrap(),
                FitZone::Shaft,
                cadmpeg_core::text::NonBlankString::new("7").unwrap(),
            ),
            mate: None,
            deviations: None,
        }),
        None,
    )]);
    let findings = pmi_errors(&mut ir);
    assert_eq!(findings.len(), 1, "{findings:#?}");
    assert_eq!(
        findings[0].rule.as_str(),
        "pmi.dimension-designation-not-capital-letters-only"
    );
}

#[test]
fn basic_and_single_limit_need_a_stated_nominal() {
    let length = || Some(literal(10.0, PmiQuantity::Length));
    let mut ir = document([
        stating(
            PmiDimensionKind::Size,
            length(),
            Some(Tolerance::Basic),
            Some(2),
        ),
        stating(
            PmiDimensionKind::Size,
            length(),
            Some(Tolerance::SingleLimit(LimitSide::Minimum)),
            None,
        ),
    ]);
    assert_no_pmi_errors(&mut ir);

    let mut ir = document([
        stating(PmiDimensionKind::Size, None, Some(Tolerance::Basic), None),
        stating(
            PmiDimensionKind::Size,
            None,
            Some(Tolerance::SingleLimit(LimitSide::Maximum)),
            None,
        ),
    ]);
    assert_errors(&mut ir, "pmi.single-limit-tolerance-without-nominal", 1);
}

#[test]
fn decimals_are_a_length_or_angle_key() {
    let mut ir = document([
        stating(
            PmiDimensionKind::Size,
            Some(literal(10.0, PmiQuantity::Length)),
            None,
            Some(2),
        ),
        stating(
            PmiDimensionKind::Angular,
            Some(literal(0.5, PmiQuantity::Angle)),
            None,
            Some(1),
        ),
        stating(PmiDimensionKind::Size, None, None, Some(2)),
        stating(PmiDimensionKind::Angular, None, None, Some(1)),
        stating(
            PmiDimensionKind::Native(named("offset")),
            Some(literal(10.0, PmiQuantity::Length)),
            None,
            Some(2),
        ),
        stating(PmiDimensionKind::Size, None, None, None),
    ]);
    assert_no_pmi_errors(&mut ir);

    let mut ir = document([
        stating(
            PmiDimensionKind::Native(named("ratio")),
            Some(literal(0.5, PmiQuantity::Ratio)),
            None,
            Some(2),
        ),
        stating(
            PmiDimensionKind::Area {
                holes_excluded: None,
            },
            None,
            None,
            Some(2),
        ),
        stating(PmiDimensionKind::Native(named("note")), None, None, Some(2)),
    ]);
    assert_errors(
        &mut ir,
        "pmi.dimension-states-decimals-no-nominal-length",
        3,
    );
}

fn warnings(ir: &mut CadIr) -> Vec<Finding> {
    ir.finalize();
    validate_neutral(ir)
        .expect("validate the neutral model")
        .findings
        .into_iter()
        .filter(|finding| finding.check == Check::Pmi && finding.severity == Severity::Warning)
        .collect()
}

#[test]
fn a_bound_dimension_restating_its_parameters_decimals_is_a_warning() {
    let mut ir = bound_document(
        [("length", ValueKind::Quantity(Quantity::LENGTH))],
        [stating(
            PmiDimensionKind::Size,
            Some(Dimension::Parameter(parameter_id("length"))),
            None,
            Some(2),
        )],
    );
    ir.design.parameters[0].decimals = Some(3);
    assert!(warnings(&mut ir).is_empty());
    ir.design.parameters[0].decimals = Some(2);
    let found = warnings(&mut ir);
    assert_eq!(found.len(), 1, "{found:#?}");
    assert_eq!(
        found[0].rule.as_str(),
        "pmi.dimension-restates-decimals-parameter-nominal-binds",
        "{found:#?}"
    );
}

fn part_rule(ir: &mut CadIr, general: cadmpeg_ir::products::GeneralTolerance) {
    let part = cadmpeg_ir::test_support::design::id::<ProductDefinitionId>("definition", "part");
    ir.model
        .product_definitions
        .iter_mut()
        .find(|definition| definition.id == part)
        .expect("part")
        .general_tolerance = Some(general);
}

fn uniform_linear() -> cadmpeg_ir::products::GeneralTolerance {
    cadmpeg_ir::products::GeneralTolerance {
        linear: Some(cadmpeg_ir::products::LinearGeneral::Uniform(deviations(
            -0.1, 0.1,
        ))),
        ..cadmpeg_ir::products::GeneralTolerance::new()
    }
}

#[test]
fn a_general_dimension_takes_its_contexts_rule() {
    let mut ir = cadmpeg_ir::test_support::design::document();
    let face = ir.geometry.faces[0].id.clone();
    let mut dimension = PmiDimension::new(PmiDimensionKind::Size);
    dimension.tolerance = Some(Tolerance::General);
    ir.model.pmi.push(PmiAnnotation::new(
        pmi_id("general"),
        vec![InstanceTarget::new(PmiTarget::Face { face: face.clone() })],
        PmiDefinition::Dimension(dimension),
    ));
    assert_errors(
        &mut ir,
        "pmi.dimension-tolerance-general-states-no-general",
        1,
    );

    part_rule(&mut ir, uniform_linear());
    assert_no_pmi_errors(&mut ir);

    part_rule(
        &mut ir,
        cadmpeg_ir::products::GeneralTolerance {
            linear: Some(cadmpeg_ir::products::LinearGeneral::Iso2768(
                cadmpeg_ir::products::LinearGeneralClass::Fine,
            )),
            ..cadmpeg_ir::products::GeneralTolerance::new()
        },
    );
    assert_errors(
        &mut ir,
        "pmi.dimension-tolerance-general-general-tolerance-states",
        1,
    );
    let PmiDefinition::Dimension(dimension) = &mut ir.model.pmi[0].definition else {
        panic!("dimension");
    };
    dimension.nominal = Some(Dimension::Literal(
        PmiValue::new(10.0, PmiQuantity::Length).expect("finite length"),
    ));
    assert_no_pmi_errors(&mut ir);

    ir.model.pmi[0].targets.push(unresolved("aspect"));
    assert_errors(
        &mut ir,
        "pmi.dimension-tolerance-general-targets-name-no-context",
        1,
    );

    ir.model.pmi[0].targets.pop();
    let other = cadmpeg_ir::test_support::design::id::<ProductDefinitionId>("definition", "other");
    ir.model
        .product_definitions
        .push(cadmpeg_ir::products::ProductDefinition::new(
            other.clone(),
            cadmpeg_ir::products::Storage::Embedded,
        ));
    ir.model.pmi[0]
        .targets
        .push(InstanceTarget::new(PmiTarget::Product { product: other }));
    assert_errors(
        &mut ir,
        "pmi.dimension-tolerance-general-targets-name-more-than-one",
        1,
    );
}

#[test]
fn a_general_dimension_on_a_feature_uses_the_scope_owner() {
    let mut ir = cadmpeg_ir::test_support::design::document();
    let mut dimension = PmiDimension::new(PmiDimensionKind::Size);
    dimension.tolerance = Some(Tolerance::General);
    ir.model.pmi.push(PmiAnnotation::new(
        pmi_id("feature"),
        vec![InstanceTarget::new(PmiTarget::Feature {
            feature: cadmpeg_ir::test_support::design::feature("fillet"),
        })],
        PmiDefinition::Dimension(dimension),
    ));
    assert_errors(
        &mut ir,
        "pmi.dimension-tolerance-general-states-no-general",
        1,
    );
    part_rule(&mut ir, uniform_linear());
    assert_no_pmi_errors(&mut ir);
}

#[test]
fn a_curve_length_path_is_part_of_the_context() {
    let mut ir = cadmpeg_ir::test_support::design::document();
    let face = ir.geometry.faces[0].id.clone();
    let mut dimension = PmiDimension::new(PmiDimensionKind::CurveLength {
        path: vec![InstanceTarget::new(PmiTarget::Face { face })],
    });
    dimension.tolerance = Some(Tolerance::General);
    ir.model.pmi.push(PmiAnnotation::new(
        pmi_id("length"),
        Vec::new(),
        PmiDefinition::Dimension(dimension),
    ));
    part_rule(&mut ir, uniform_linear());
    assert_no_pmi_errors(&mut ir);
}

#[test]
fn a_bound_dimension_restating_its_parameters_tolerance_is_a_warning() {
    let mut ir = bound_document(
        [("length", ValueKind::Quantity(Quantity::LENGTH))],
        [stating(
            PmiDimensionKind::Size,
            Some(Dimension::Parameter(parameter_id("length"))),
            Some(Tolerance::Deviations(deviations(-0.1, 0.1))),
            Some(2),
        )],
    );
    ir.design.parameters[0].tolerance = Some(Tolerance::Deviations(deviations(-0.1, 0.2)));
    assert!(warnings(&mut ir).is_empty());

    ir.design.parameters[0].tolerance = Some(Tolerance::Deviations(deviations(-0.1, 0.1)));
    let found = warnings(&mut ir);
    assert_eq!(found.len(), 1, "{found:#?}");
    assert_eq!(
        found[0].rule.as_str(),
        "pmi.dimension-restates-tolerance-parameter-nominal-binds"
    );
}

#[test]
fn a_negated_dimension_compares_its_tolerance_with_the_parameters_mirrored() {
    let negated = |tolerance: Tolerance| {
        let mut ir = bound_document(
            [("length", ValueKind::Quantity(Quantity::LENGTH))],
            [stating(
                PmiDimensionKind::Size,
                Some(Dimension::Negated(parameter_id("length"))),
                Some(tolerance),
                None,
            )],
        );
        ir.design.parameters[0].tolerance = Some(Tolerance::Deviations(deviations(-0.1, 0.2)));
        warnings(&mut ir)
    };
    let found = negated(Tolerance::Deviations(deviations(-0.2, 0.1)));
    assert_eq!(found.len(), 1, "{found:#?}");
    assert_eq!(
        found[0].rule.as_str(),
        "pmi.dimension-restates-tolerance-parameter-nominal-binds"
    );
    assert!(negated(Tolerance::Deviations(deviations(-0.1, 0.2))).is_empty());
}

fn pmi_id(key: &str) -> PmiId {
    PmiId::mint(format!("test:model:pmi#{key}")).expect("valid identity")
}

fn drawing(key: &str, definition: DrawingDefinition) -> Drawing {
    Drawing::new(
        DrawingId::mint(format!("test:model:drawing#{key}")).expect("valid identity"),
        definition,
    )
}

fn unresolved(name: &str) -> InstanceTarget<PmiTarget> {
    InstanceTarget::new(PmiTarget::unresolved(
        cadmpeg_ir::codec_id!("step"),
        NonBlankString::new(name).expect("nonempty source name"),
    ))
}

fn point(x: f64, y: f64) -> FiniteVector<2> {
    FiniteVector::<2>::new([x, y]).expect("finite point")
}

fn display(anchors: Vec<FiniteVector<2>>, negated: Option<bool>) -> PresentationForm {
    PresentationForm::Dimension(DimensionDisplay {
        negated,
        anchors,
        ..DimensionDisplay::new()
    })
}

fn shown(key: &str, placement: Option<Placement>, form: Option<PresentationForm>) -> PmiAnnotation {
    let mut presentation = Presentation::new(None, placement, Vec::new());
    presentation.form = form;
    PmiAnnotation::new(
        pmi_id(key),
        Vec::new(),
        PmiDefinition::Presentation(presentation),
    )
}

fn with_dimension(dimension: PmiDimension) -> CadIr {
    let mut ir = CadIr::empty();
    ir.model.pmi.push(PmiAnnotation::new(
        pmi_id("dimension"),
        Vec::new(),
        PmiDefinition::Dimension(dimension),
    ));
    ir
}

#[test]
fn a_view_element_names_a_view_and_states_no_instance() {
    let view = drawing("front", DrawingDefinition::View(Box::default()));
    let view_id = view.id.clone();
    let target = |path| InstanceTarget {
        entity: PmiTarget::ViewElement {
            view: view_id.clone(),
            element: None,
        },
        path,
        state: None,
    };
    let mut ir = CadIr::empty();
    ir.model.drawings.push(view);
    ir.model.pmi.push(PmiAnnotation::new(
        pmi_id("datum"),
        vec![target(Some(cadmpeg_ir::design::selection::OccurrencePath(
            Vec::new(),
        )))],
        PmiDefinition::Datum {
            identification: None,
        },
    ));
    assert_errors(&mut ir, "pmi.view-element-states-instance", 1);

    let mut ir = CadIr::empty();
    let mut view = drawing("front", DrawingDefinition::View(Box::default()));
    ir.model.pmi.push(PmiAnnotation::new(
        pmi_id("datum"),
        vec![InstanceTarget::new(PmiTarget::ViewElement {
            view: view.id.clone(),
            element: Some(ViewElementRef::Curve(0)),
        })],
        PmiDefinition::Datum {
            identification: None,
        },
    ));
    ir.model.drawings.push(view.clone());
    assert_errors(&mut ir, "pmi.view-element-curve-out-of-range", 1);
    let DrawingDefinition::View(curves) = &mut view.definition else {
        panic!("view");
    };
    curves.curves.push(cadmpeg_ir::drawings::DrawingCurve {
        visibility: Some(cadmpeg_ir::drawings::CurveVisibility::Visible),
        source: Some(cadmpeg_ir::drawings::CurveSource::Cosmetic),
        ..cadmpeg_ir::drawings::DrawingCurve::new(
            cadmpeg_ir::drawings::DrawingCurveGeometry::Line {
                start: point(0.0, 0.0),
                end: point(1.0, 0.0),
            },
        )
    });
    ir.model.drawings[0] = view;
    assert_no_pmi_errors(&mut ir);

    let mut ir = CadIr::empty();
    ir.model.pmi.push(PmiAnnotation::new(
        pmi_id("datum"),
        vec![InstanceTarget::new(PmiTarget::ViewElement {
            view: DrawingId::mint("test:model:drawing#missing").expect("valid identity"),
            element: None,
        })],
        PmiDefinition::Datum {
            identification: None,
        },
    ));
    assert_errors(&mut ir, "pmi.view-element-names-no-view", 1);
}

#[test]
fn angle_selection_sheet_axis_and_measured_view_name_what_they_measure() {
    let mut size = PmiDimension::new(PmiDimensionKind::Size);
    size.angle_selection = Some(AngleSelection::Small);
    let mut ir = with_dimension(size);
    assert_errors(&mut ir, "pmi.angle-selection-not-angular", 1);

    let mut size = PmiDimension::new(PmiDimensionKind::Size);
    size.along = Some(MeasuredAlong::SheetY);
    let mut ir = with_dimension(size);
    assert_errors(&mut ir, "pmi.sheet-axis-without-view-or-sheet", 1);

    let mut size = PmiDimension::new(PmiDimensionKind::Size);
    size.measured = Some(MeasuredIn::View(
        DrawingId::mint("test:model:drawing#missing").expect("valid identity"),
    ));
    let mut ir = with_dimension(size);
    assert_errors(&mut ir, "pmi.measured-in-names-no-view", 1);

    let front = drawing("front", DrawingDefinition::View(Box::default()));
    let page = drawing("sheet", DrawingDefinition::Sheet(Sheet::default()));
    for (named, along, rule) in [
        (
            &front,
            MeasuredAlong::SheetX,
            "pmi.measured-in-names-no-sheet",
        ),
        (
            &page,
            MeasuredAlong::Direction(NonzeroVector::new([1.0, 0.0, 0.0]).expect("nonzero")),
            "pmi.model-direction-on-sheet",
        ),
    ] {
        let mut size = PmiDimension::new(PmiDimensionKind::Size);
        size.measured = Some(MeasuredIn::Sheet(named.id.clone()));
        size.along = Some(along);
        let mut ir = with_dimension(size);
        ir.model.drawings.extend([front.clone(), page.clone()]);
        assert_errors(&mut ir, rule, 1);
    }
}

#[test]
fn first_side_divides_only_a_kind_that_has_sides_and_stays_in_range() {
    let mut size = PmiDimension::new(PmiDimensionKind::Size);
    size.first_side = NonZeroU32::new(1);
    let mut ir = with_dimension(size);
    ir.model.pmi[0].targets = vec![unresolved("a"), unresolved("b")];
    assert_errors(&mut ir, "pmi.first-side-on-other-kind", 1);

    let mut location = PmiDimension::new(PmiDimensionKind::Location);
    location.first_side = NonZeroU32::new(1);
    let mut ir = with_dimension(location);
    assert_errors(&mut ir, "pmi.first-side-out-of-range", 1);

    let mut location = PmiDimension::new(PmiDimensionKind::DirectedLocation);
    location.first_side = NonZeroU32::new(1);
    let mut ir = with_dimension(location);
    ir.model.pmi[0].targets = vec![unresolved("a"), unresolved("b")];
    assert_no_pmi_errors(&mut ir);

    let mut ir = with_dimension(PmiDimension::new(PmiDimensionKind::Location));
    ir.model.pmi[0].targets = vec![unresolved("a"), unresolved("b")];
    assert_no_pmi_errors(&mut ir);
}

#[test]
fn a_marked_annotation_with_a_dangling_target_keeps_the_finding() {
    let mut ir = with_dimension(PmiDimension::new(PmiDimensionKind::Size));
    ir.model.pmi[0].targets = vec![InstanceTarget::new(PmiTarget::Face {
        face: cadmpeg_ir::ids::FaceId::mint("test:model:face#missing").expect("valid identity"),
    })];
    ir.model.pmi[0].unstated = Some(cadmpeg_ir::topology::Unstated::Members);
    assert_no_pmi_errors(&mut ir);
    let findings: Vec<_> = crate::validate::validate_neutral(&ir)
        .expect("validate")
        .findings
        .into_iter()
        .filter(|finding| {
            finding.check == Check::ReferentialIntegrity
                && finding.rule.as_str() == "referential_integrity.unresolved-typed-reference"
                && finding.missing.as_deref() == Some("test:model:face#missing")
        })
        .collect();
    assert_eq!(findings.len(), 1, "{findings:#?}");
}

#[test]
fn a_presentation_curve_and_asset_name_records() {
    let mut ir = cadmpeg_ir::examples::unit_cube().expect("valid unit cube fixture");
    let curve = ir.geometry.curves[0].id.clone();
    let mut carried = Presentation::new(None, None, Vec::new());
    carried.curves = vec![curve];
    ir.model.pmi.push(PmiAnnotation::new(
        pmi_id("show"),
        Vec::new(),
        PmiDefinition::Presentation(carried),
    ));
    assert_no_pmi_errors(&mut ir);

    let mut ir = CadIr::empty();
    let mut missing = Presentation::new(None, None, Vec::new());
    missing.curves = vec![CurveId::mint("test:geometry:curve#missing").expect("valid identity")];
    ir.model.pmi.push(PmiAnnotation::new(
        pmi_id("show"),
        Vec::new(),
        PmiDefinition::Presentation(missing),
    ));
    assert_no_pmi_errors(&mut ir);
    let curve_missing: Vec<_> = crate::validate::validate_neutral(&ir)
        .expect("validate")
        .findings
        .into_iter()
        .filter(|finding| {
            finding.rule.as_str() == "referential_integrity.unresolved-typed-reference"
                && finding.missing.as_deref() == Some("test:geometry:curve#missing")
        })
        .collect();
    assert_eq!(curve_missing.len(), 1, "{curve_missing:#?}");

    let mut ir = CadIr::empty();
    let mut missing = Presentation::new(None, None, Vec::new());
    missing.assets = vec![
        cadmpeg_ir::assets::AssetId::mint("test:model:asset#missing").expect("valid identity"),
    ];
    ir.model.pmi.push(PmiAnnotation::new(
        pmi_id("show"),
        Vec::new(),
        PmiDefinition::Presentation(missing),
    ));
    assert_no_pmi_errors(&mut ir);
    let asset_missing: Vec<_> = crate::validate::validate_neutral(&ir)
        .expect("validate")
        .findings
        .into_iter()
        .filter(|finding| {
            finding.rule.as_str() == "referential_integrity.unresolved-typed-reference"
                && finding.missing.as_deref() == Some("test:model:asset#missing")
        })
        .collect();
    assert_eq!(asset_missing.len(), 1, "{asset_missing:#?}");
}

#[test]
fn a_note_states_a_text_that_can_be_blank() {
    let mut ir = CadIr::empty();
    ir.model.pmi.push(PmiAnnotation::new(
        pmi_id("note"),
        Vec::new(),
        PmiDefinition::Note { text: " ".into() },
    ));
    assert_no_pmi_errors(&mut ir);
    ir.model.pmi[0].definition = PmiDefinition::Note {
        text: String::new(),
    };
    assert_errors(&mut ir, "pmi.note-without-text", 1);
}

#[test]
fn a_dimension_display_states_at_most_two_anchors() {
    let mut ir = CadIr::empty();
    ir.model.pmi.push(shown(
        "show",
        Some(Placement::plane(Transform::identity())),
        Some(display(
            vec![point(0.0, 0.0), point(1.0, 0.0), point(2.0, 0.0)],
            None,
        )),
    ));
    assert_errors(&mut ir, "pmi.dimension-anchors-exceed-two", 1);
}

#[test]
fn negated_or_line_directions_are_refused_on_an_angular_dimension() {
    let angular = PmiDimension::new(PmiDimensionKind::Angular);
    let mut ir = with_dimension(angular);
    let semantic = ir.model.pmi[0].id.clone();
    let mut presentation = Presentation::new(None, None, vec![semantic.clone()]);
    presentation.form = Some(display(Vec::new(), Some(true)));
    ir.model.pmi.push(PmiAnnotation::new(
        pmi_id("show"),
        Vec::new(),
        PmiDefinition::Presentation(presentation),
    ));
    assert_errors(&mut ir, "pmi.negated-or-line-directions-on-angular", 1);

    let mut ir = with_dimension(PmiDimension::new(PmiDimensionKind::Angular));
    let semantic = ir.model.pmi[0].id.clone();
    let mut presentation = Presentation::new(
        None,
        Some(Placement::plane(Transform::identity())),
        vec![semantic],
    );
    presentation.form = Some(PresentationForm::Dimension(DimensionDisplay {
        line_directions: Some(cadmpeg_ir::pmi::display::LineDirections {
            dimension_line: cadmpeg_ir::scalar::Angle::new(0.0).expect("finite angle"),
            extension_lines: cadmpeg_ir::scalar::Angle::new(1.0).expect("finite angle"),
        }),
        ..DimensionDisplay::new()
    }));
    ir.model.pmi.push(PmiAnnotation::new(
        pmi_id("show"),
        Vec::new(),
        PmiDefinition::Presentation(presentation),
    ));
    assert_errors(&mut ir, "pmi.negated-or-line-directions-on-angular", 1);
}

#[test]
fn a_placement_states_one_frame() {
    let skewed = Transform::affine([
        [2.0, 0.0, 0.0, 0.0],
        [0.0, 1.0, 0.0, 0.0],
        [0.0, 0.0, 1.0, 0.0],
    ])
    .expect("finite rows");
    let mut ir = CadIr::empty();
    ir.model.pmi.push(shown(
        "show",
        Some(Placement::Plane {
            plane: skewed,
            at: None,
            rotation: None,
        }),
        None,
    ));
    assert_errors(&mut ir, "pmi.placement-plane-not-rigid", 1);

    let mut ir = CadIr::empty();
    ir.model.pmi.push(shown(
        "show",
        Some(Placement::Drawing {
            on: DrawingId::mint("test:model:drawing#missing").expect("valid identity"),
            at: None,
            rotation: None,
        }),
        None,
    ));
    assert_errors(&mut ir, "pmi.placement-drawing-names-no-drawing", 1);

    let mut ir = CadIr::empty();
    let template = drawing("border", DrawingDefinition::Template(Template::default()));
    let on = template.id.clone();
    ir.model.drawings.push(template);
    ir.model.pmi.push(shown(
        "show",
        Some(Placement::Drawing {
            on,
            at: None,
            rotation: None,
        }),
        None,
    ));
    assert_errors(&mut ir, "pmi.placement-drawing-names-no-drawing", 1);

    let mut ir = CadIr::empty();
    ir.model.pmi.push(shown(
        "show",
        None,
        Some(display(vec![point(1.0, 1.0)], None)),
    ));
    assert_errors(&mut ir, "pmi.two-dimensional-member-without-frame", 1);
}

#[test]
fn an_annotation_placement_names_a_framed_presentation_and_does_not_cycle() {
    let mut ir = CadIr::empty();
    let id = pmi_id("loop");
    let mut presentation = Presentation::new(
        None,
        Some(Placement::Annotation {
            on: id.clone(),
            at: None,
            rotation: None,
        }),
        Vec::new(),
    );
    ir.model.pmi.push(PmiAnnotation::new(
        id,
        Vec::new(),
        PmiDefinition::Presentation(presentation.clone()),
    ));
    assert_errors(&mut ir, "pmi.placement-annotation-cycle", 1);

    let mut ir = CadIr::empty();
    presentation.placement = Some(Placement::Annotation {
        on: pmi_id("missing"),
        at: None,
        rotation: None,
    });
    ir.model.pmi.push(PmiAnnotation::new(
        pmi_id("show"),
        Vec::new(),
        PmiDefinition::Presentation(presentation),
    ));
    assert_errors(&mut ir, "pmi.placement-annotation-names-no-presentation", 1);

    let mut ir = CadIr::empty();
    let referent = pmi_id("referent");
    ir.model.pmi.push(PmiAnnotation::new(
        referent.clone(),
        Vec::new(),
        PmiDefinition::Presentation(Presentation::new(None, None, Vec::new())),
    ));
    ir.model.pmi.push(PmiAnnotation::new(
        pmi_id("show"),
        Vec::new(),
        PmiDefinition::Presentation(Presentation::new(
            None,
            Some(Placement::Annotation {
                on: referent,
                at: None,
                rotation: None,
            }),
            Vec::new(),
        )),
    ));
    assert_errors(&mut ir, "pmi.placement-annotation-without-frame", 1);
}

#[test]
fn one_key_is_not_both_a_native_option_and_a_source_setting() {
    let mut ir = CadIr::empty();
    let mut annotation = PmiAnnotation::new(
        pmi_id("datum"),
        Vec::new(),
        PmiDefinition::Datum {
            identification: None,
        },
    );
    let key = cadmpeg_ir::codec_name!("step:flag");
    let value = cadmpeg_ir::design::options::NativeOption::Bool(
        cadmpeg_ir::design::dimension::Dimension::Literal(true),
    );
    annotation.native_options.insert(key.clone(), value.clone());
    annotation.source_settings.insert(key, value);
    ir.model.pmi.push(annotation);
    assert_errors(&mut ir, "pmi.key-both-native-options-source-settings", 1);
}

#[test]
fn an_annotation_target_is_a_dimension_that_a_geometric_tolerance_tolerances() {
    let on = |key: &str| -> InstanceTarget<PmiTarget> {
        PmiTarget::Annotation {
            annotation: pmi_id(key),
        }
        .into()
    };
    let dimension = |key: &str, kind, targets| {
        let dimension = PmiDimension::new(kind);
        PmiAnnotation::new(pmi_id(key), targets, PmiDefinition::Dimension(dimension))
    };
    let datum = |targets| {
        let definition = PmiDefinition::Datum {
            identification: None,
        };
        PmiAnnotation::new(pmi_id("datum"), targets, definition)
    };
    let mut note = shown("note", None, None);
    note.targets = vec![on("size")];
    let misplaced = "pmi.annotation-target-misplaced";
    let path = PmiDimensionKind::CurveLength {
        path: vec![on("size")],
    };
    for (annotation, rule, count) in [
        (tolerance("on", vec![on("size")], Vec::new()), misplaced, 0),
        (
            tolerance("on", vec![on("absent")], Vec::new()),
            "referential_integrity.unresolved-typed-reference",
            1,
        ),
        (
            tolerance("on", vec![on("on")], Vec::new()),
            "pmi.unresolved-pmi-target",
            1,
        ),
        (datum(vec![on("size")]), misplaced, 1),
        (
            dimension("other", PmiDimensionKind::Size, vec![on("size")]),
            misplaced,
            1,
        ),
        (dimension("path", path, Vec::new()), misplaced, 1),
        (note, misplaced, 1),
        (
            tolerance("on", Vec::new(), vec![projection(vec![on("size")])]),
            misplaced,
            1,
        ),
    ] {
        let mut ir = CadIr::empty();
        let size = dimension("size", PmiDimensionKind::Size, Vec::new());
        ir.model.pmi = vec![size, annotation];
        if rule == "referential_integrity.unresolved-typed-reference" {
            assert_no_pmi_errors(&mut ir);
            let findings: Vec<_> = crate::validate::validate_neutral(&ir)
                .expect("validate")
                .findings
                .into_iter()
                .filter(|finding| {
                    finding.check == Check::ReferentialIntegrity
                        && finding.rule.as_str() == rule
                        && finding.missing.as_deref() == Some("test:model:pmi#absent")
                })
                .collect();
            assert_eq!(findings.len(), count, "{findings:#?}");
        } else {
            assert_errors(&mut ir, rule, count);
        }
    }
}

fn projection(end: Vec<InstanceTarget<PmiTarget>>) -> ToleranceProjection {
    ToleranceProjection {
        end,
        ..ToleranceProjection::new(cadmpeg_ir::scalar::PositiveLength::new(1.0).expect("positive"))
    }
}

fn tolerance(
    key: &str,
    targets: Vec<InstanceTarget<PmiTarget>>,
    projections: Vec<ToleranceProjection>,
) -> PmiAnnotation {
    let magnitude = PmiValue::new(0.1, PmiQuantity::Length).expect("finite");
    let definition = PmiDefinition::GeometricTolerance {
        tolerance: GeometricToleranceKind::Position,
        magnitude: Some(PmiMagnitude::new(magnitude).expect("not negative")),
        defined_unit: None,
        defined_area_unit: None,
        defined_area_second_unit: None,
        datum_system: None,
        modifiers: Vec::new(),
        displacement: None,
        maximum_upper: None,
        composite_of: None,
        zones: vec![ToleranceZone {
            projections,
            ..ToleranceZone::new(ToleranceZoneForm::Spherical)
        }],
    };
    PmiAnnotation::new(pmi_id(key), targets, definition)
}

#[test]
fn a_tolerance_without_a_magnitude_keeps_its_zone_and_largest_value() {
    let mut ir = CadIr::empty();
    let mut annotation = tolerance("t", Vec::new(), Vec::new());
    let PmiDefinition::GeometricTolerance {
        magnitude,
        modifiers,
        maximum_upper,
        ..
    } = &mut annotation.definition
    else {
        panic!("a tolerance");
    };
    *magnitude = None;
    *maximum_upper = cadmpeg_ir::scalar::PositiveLength::new(0.05);
    modifiers.push(ToleranceModifier::MaximumMaterialRequirement);
    let value = cadmpeg_core::serde_erase::json::to_value(&annotation.definition).expect("write");
    assert!(value.get("magnitude").is_none());
    let read: PmiDefinition = cadmpeg_core::serde_erase::json::from_value(value).expect("read");
    assert_eq!(read, annotation.definition);
    ir.model.pmi = vec![annotation];
    assert_no_pmi_errors(&mut ir);
}

#[test]
fn a_largest_value_needs_a_material_modifier() {
    for (modifier, errors) in [
        (ToleranceModifier::MaximumMaterialRequirement, 0),
        (ToleranceModifier::LeastMaterialRequirement, 0),
        (ToleranceModifier::FreeState, 1),
        (
            ToleranceModifier::Native(named("maximum_material_requirement")),
            1,
        ),
    ] {
        let mut annotation = tolerance("t", Vec::new(), Vec::new());
        let PmiDefinition::GeometricTolerance {
            modifiers,
            maximum_upper,
            ..
        } = &mut annotation.definition
        else {
            panic!("a tolerance");
        };
        *maximum_upper = cadmpeg_ir::scalar::PositiveLength::new(0.5);
        modifiers.push(modifier);
        let mut ir = CadIr::empty();
        ir.model.pmi = vec![annotation];
        assert_errors(
            &mut ir,
            "pmi.inconsistent-geometric-tolerance-zone-constraints",
            errors,
        );
    }
}

#[test]
fn a_projected_zone_is_a_modifier_or_a_projection() {
    let projections = || {
        let end = vec![InstanceTarget::new(PmiTarget::unresolved(
            cadmpeg_ir::codec_id!("test"),
            cadmpeg_core::nonblank_literal!("top"),
        ))];
        vec![projection(end)]
    };
    for (projections, errors) in [(Vec::new(), 0), (projections(), 1)] {
        let mut annotation = tolerance("t", Vec::new(), projections);
        let PmiDefinition::GeometricTolerance { modifiers, .. } = &mut annotation.definition else {
            panic!("a tolerance");
        };
        modifiers.push(ToleranceModifier::ProjectedZone { length: None });
        let mut ir = CadIr::empty();
        ir.model.pmi = vec![annotation];
        assert_errors(&mut ir, "pmi.projected-zone-stated-twice", errors);
    }
}

#[test]
fn a_theoretically_exact_modifier_stands_beside_a_tolerance_that_is_not_basic() {
    for (tolerance, errors) in [
        (Some(Tolerance::Deviations(deviations(-0.1, 0.1))), 0),
        (Some(Tolerance::Basic), 1),
        (None, 1),
    ] {
        let nominal = Some(literal(10.0, PmiQuantity::Length));
        let mut dimension = stating(PmiDimensionKind::Size, nominal, tolerance, None);
        dimension
            .modifiers
            .insert(DimensionModifier::TheoreticallyExact);
        assert_errors(
            &mut document([dimension]),
            "pmi.theoretically-exact-without-other-tolerance",
            errors,
        );
    }
}

#[test]
fn a_projected_zone_states_its_end_or_is_marked() {
    let mut ir = CadIr::empty();
    ir.model.pmi = vec![tolerance("t", Vec::new(), vec![projection(Vec::new())])];
    assert_errors(&mut ir, "pmi.projection-without-end", 1);
    ir.model.pmi[0].unstated = Some(cadmpeg_ir::topology::Unstated::Members);
    assert_no_pmi_errors(&mut ir);
}

#[test]
fn a_datum_target_names_a_datum_and_is_placed_rigidly_in_one_definition() {
    let target = |datum: Option<&str>, placement, movable, on_product: bool, parts: usize| {
        let mut ir = cadmpeg_ir::examples::unit_cube().expect("unit cube");
        cadmpeg_ir::examples::add_document_root(&mut ir);
        for part in 1..parts {
            let id = format!("test:model:product-definition#part{part}");
            let definition = cadmpeg_ir::products::ProductDefinition::new(
                ProductDefinitionId::mint(id).expect("valid identity"),
                cadmpeg_ir::products::Storage::Embedded,
            );
            ir.model.product_definitions.push(definition);
        }
        let product = ir.model.product_definitions[0].id.clone();
        let targets = on_product.then(|| PmiTarget::Product { product }.into());
        ir.model.pmi = vec![
            PmiAnnotation::new(
                pmi_id("datum"),
                Vec::new(),
                PmiDefinition::Datum {
                    identification: None,
                },
            ),
            PmiAnnotation::new(
                pmi_id("target"),
                targets.into_iter().collect(),
                PmiDefinition::DatumTarget {
                    form: None,
                    identification: None,
                    datum: datum.map(pmi_id),
                    placement,
                    movable,
                    basis: Vec::new(),
                },
            ),
        ];
        ir
    };
    let mut scaled = cadmpeg_ir::transform::Transform::identity().affine_rows();
    scaled[0][0] = 2.0;
    let scaled = cadmpeg_ir::transform::Transform::affine(scaled);
    let rigid = Some(cadmpeg_ir::transform::Transform::identity());
    let moves = |direction| {
        Some(Movable {
            direction,
            ..Movable::new()
        })
    };
    let up = cadmpeg_ir::scalar::NonzeroVector::new([0.0, 0.0, 1.0]);
    assert_no_pmi_errors(&mut target(Some("datum"), rigid, moves(up), true, 2));
    assert_no_pmi_errors(&mut target(None, rigid, moves(up), false, 1));
    assert_no_pmi_errors(&mut target(None, None, moves(None), false, 2));
    let mut not_datum = target(Some("target"), None, None, true, 1);
    assert_errors(&mut not_datum, "pmi.datum-target-names-no-datum", 1);
    let mut not_rigid = target(None, scaled, None, true, 1);
    assert_errors(&mut not_rigid, "pmi.datum-target-placement-not-rigid", 1);
    let no_frame = "pmi.datum-target-coordinates-without-context";
    for mut ir in [
        target(None, rigid, None, false, 2),
        target(None, None, moves(up), false, 2),
    ] {
        assert_errors(&mut ir, no_frame, 1);
        ir.model.pmi[1].unstated = Some(cadmpeg_ir::topology::Unstated::Members);
        assert_no_pmi_errors(&mut ir);
    }
}

#[test]
fn long_acyclic_placement_annotation_chain_validates_without_stack_overflow() {
    let count = 30_000;
    let mut ir = CadIr::empty();
    let id = |index: usize| PmiId::mint(format!("test:model:pmi#{index}")).expect("valid identity");
    for index in 0..count {
        let placement = if index + 1 < count {
            Placement::Annotation {
                on: id(index + 1),
                at: None,
                rotation: None,
            }
        } else {
            Placement::Plane {
                plane: Transform::identity(),
                at: None,
                rotation: None,
            }
        };
        let presentation = Presentation::new(None, Some(placement), Vec::new());
        ir.model.pmi.push(PmiAnnotation::new(
            id(index),
            Vec::new(),
            PmiDefinition::Presentation(presentation),
        ));
    }
    let findings = pmi_errors(&mut ir);
    assert!(findings.is_empty(), "{findings:#?}");
}
