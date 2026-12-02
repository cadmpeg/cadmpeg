// SPDX-License-Identifier: Apache-2.0

use std::collections::BTreeMap;
use std::num::NonZeroU32;

use cadmpeg_core::text::NonBlankString;

use crate::design::dimension::Dimension;
use crate::design::names::NativeName;
use crate::design::parameter::{
    DesignParameter, Deviations, FitDeviations, LimitSide, ParameterDefinition, Tolerance,
};
use crate::design::units::{Quantity, ValueKind};
use crate::document::CadIr;
use crate::drawings::{Drawing, DrawingDefinition, DrawingId, Sheet, Template};
use crate::features::ParameterId;
use crate::ids::CurveId;
use crate::ids::{PmiId, ProductDefinitionId};
use crate::pmi::modifiers::ToleranceModifier;
use crate::pmi::zones::{ToleranceProjection, ToleranceZone, ToleranceZoneForm};
use crate::pmi::{
    AngleSelection, DimensionDisplay, DimensionModifier, FitZone, GeometricToleranceKind,
    LimitsAndFits, MeasuredAlong, MeasuredIn, Movable, Placement, PmiAnnotation, PmiDefinition,
    PmiDimension, PmiDimensionKind, PmiMagnitude, PmiQuantity, PmiTarget, PmiValue, Presentation,
    PresentationForm, ViewElementRef,
};
use crate::references::InstanceTarget;
use crate::report::check::{Check, Finding};
use crate::report::Severity;
use crate::scalar::FiniteReal;
use crate::transform::Transform;
use crate::units::{FiniteVector, NonzeroVector};
use crate::validate::validate_neutral;

fn named(text: &str) -> NativeName {
    NativeName::text(
        crate::codec_id!("test"),
        NonBlankString::new(text).expect("a name"),
    )
}

fn parameter_id(key: &str) -> ParameterId {
    ParameterId::mint(format!("test:design:parameter#{key}")).expect("valid identity")
}

fn design_parameter(key: &str, kind: ValueKind) -> DesignParameter {
    DesignParameter {
        id: parameter_id(key),
        scope: ProductDefinitionId::mint("test:model:definition#part").expect("valid identity"),
        owner: None,
        position: None,
        name: Some(NonBlankString::new(key).expect("nonblank name")),
        kind: Some(kind),
        unit: None,
        definition: ParameterDefinition::Driven,
        value: None,
        display: None,
        tolerance: None,
        decimals: None,
        comment: None,
        native_options: BTreeMap::new(),
        source_settings: BTreeMap::new(),
        native_ref: None,
    }
}

fn model_parameter(key: &str) -> crate::features::parameters::DesignParameter {
    crate::features::parameters::DesignParameter {
        product_definition: None,
        id: parameter_id(key),
        owner: None,
        ordinal: 0,
        name: key.into(),
        expression: "1mm".into(),
        display: None,
        value: None,
        dependencies: crate::features::selections::DistinctMembers::default(),
        properties: BTreeMap::new(),
        pmi: None,
        native_ref: None,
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
    validate_neutral(ir, Vec::new())
        .expect("validate the neutral model")
        .findings
        .into_iter()
        .filter(|finding| finding.check == Check::Pmi && finding.severity == Severity::Error)
        .collect()
}

#[track_caller]
fn assert_errors(ir: &mut CadIr, fragment: &str, count: usize) {
    let findings = pmi_errors(ir);
    assert_eq!(
        findings
            .iter()
            .filter(|finding| finding.message.contains(fragment))
            .count(),
        count,
        "{fragment:?} in {findings:#?}"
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

fn designation(form_variance: &str, zone: FitZone) -> LimitsAndFits {
    LimitsAndFits {
        form_variance: cadmpeg_core::text::NonBlankString::new(form_variance).unwrap(),
        zone,
        grade: cadmpeg_core::text::NonBlankString::new("7").unwrap(),
        source: None,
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
    assert_errors(&mut ir, "", 0);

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
    assert_errors(&mut ir, "is not below its upper deviation", 5);
}

#[test]
fn a_dimension_fit_and_its_mate_state_the_other_zone() {
    let mut ir = document([
        diameter(fit(Some(FitZone::Shaft), None)),
        diameter(fit(None, None)),
    ]);
    assert_errors(&mut ir, "", 0);

    let mut ir = document([
        diameter(fit(Some(FitZone::Hole), None)),
        diameter(Tolerance::Fit {
            fit: designation("H", FitZone::Shaft),
            mate: Some(designation("G", FitZone::Shaft)),
            deviations: None,
        }),
    ]);
    assert_errors(&mut ir, "fit and its mate state the same zone", 2);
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
    assert_errors(&mut ir, "", 0);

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
    assert_errors(&mut ir, "whose kind disagrees with the dimension's kind", 3);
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
    assert_errors(&mut ir, "", 0);
    let mut ir = bound_document(
        [("area", ValueKind::Quantity(Quantity::AREA))],
        [bound(
            PmiDimensionKind::Size,
            Dimension::Parameter(parameter_id("area")),
        )],
    );
    assert_errors(&mut ir, "disagrees with the dimension's kind", 1);

    let mut ir = bound_document(
        [
            ("flag", ValueKind::Boolean),
            ("label", ValueKind::Text),
            ("quantity", ValueKind::Integer),
        ],
        [other("flag"), other("label"), other("quantity")],
    );
    assert_errors(
        &mut ir,
        "whose kind is no length, angle, area, or dimensionless quantity",
        3,
    );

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
    assert_errors(&mut ir, "", 0);
}

#[test]
fn a_bound_nominal_names_a_parameter_of_the_document() {
    let mut ir = document([bound(
        PmiDimensionKind::Size,
        Dimension::Parameter(parameter_id("missing")),
    )]);
    assert_errors(&mut ir, "which is no parameter of the document", 1);

    let mut ir = document([bound(
        PmiDimensionKind::Size,
        Dimension::Parameter(parameter_id("model")),
    )]);
    ir.model.parameters.push(model_parameter("model"));
    assert_errors(&mut ir, "", 0);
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
    assert_errors(&mut ir, "", 0);

    let mut ir = document([stating(
        PmiDimensionKind::Area {
            holes_excluded: Some(true),
        },
        None,
        Some(fit(None, None)),
        None,
    )]);
    assert_errors(&mut ir, "states a fit, but its quantity is no length", 1);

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
        findings.iter().any(|finding| finding
            .message
            .contains("its quantity is no length or angle")),
        "{findings:#?}"
    );
    assert!(
        findings.iter().any(|finding| finding
            .message
            .contains("states a fit, but its quantity is no length")),
        "{findings:#?}"
    );
}

#[test]
fn a_dimension_fit_designation_is_capital_letters_and_a_grade() {
    let mut ir = document([stating(
        PmiDimensionKind::Diameter,
        None,
        Some(Tolerance::Fit {
            fit: LimitsAndFits {
                form_variance: cadmpeg_core::text::NonBlankString::new("h").unwrap(),
                zone: FitZone::Shaft,
                grade: cadmpeg_core::text::NonBlankString::new("7").unwrap(),
                source: None,
            },
            mate: None,
            deviations: None,
        }),
        None,
    )]);
    let findings = pmi_errors(&mut ir);
    assert_eq!(findings.len(), 1, "{findings:#?}");
    assert!(findings[0].message.contains("is not capital letters only"));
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
    assert_errors(&mut ir, "", 0);

    let mut ir = document([
        stating(PmiDimensionKind::Size, None, Some(Tolerance::Basic), None),
        stating(
            PmiDimensionKind::Size,
            None,
            Some(Tolerance::SingleLimit(LimitSide::Maximum)),
            None,
        ),
    ]);
    assert_errors(&mut ir, "single-limit tolerance and no nominal", 1);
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
    assert_errors(&mut ir, "", 0);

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
        "states `decimals` for a quantity that is no length or angle",
        3,
    );
}

fn warnings(ir: &mut CadIr) -> Vec<Finding> {
    ir.finalize();
    validate_neutral(ir, Vec::new())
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
    assert!(found[0].message.contains("(D60)"), "{found:#?}");
}

fn part_rule(ir: &mut CadIr, general: crate::products::GeneralTolerance) {
    let part = crate::validate::design::fixture::id::<ProductDefinitionId>("definition", "part");
    ir.model
        .product_definitions
        .iter_mut()
        .find(|definition| definition.id == part)
        .expect("part")
        .general_tolerance = Some(general);
}

fn uniform_linear() -> crate::products::GeneralTolerance {
    crate::products::GeneralTolerance {
        linear: Some(crate::products::LinearGeneral::Uniform(deviations(
            -0.1, 0.1,
        ))),
        angular: None,
    }
}

#[test]
fn a_general_dimension_takes_its_contexts_rule() {
    let mut ir = crate::validate::design::fixture::document();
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
        "states no general tolerance rule for its quantity",
        1,
    );

    part_rule(&mut ir, uniform_linear());
    assert_errors(&mut ir, "", 0);

    part_rule(
        &mut ir,
        crate::products::GeneralTolerance {
            linear: Some(crate::products::LinearGeneral::Iso2768(
                crate::products::LinearGeneralClass::Fine,
            )),
            angular: None,
        },
    );
    assert_errors(&mut ir, "states no entry for it", 1);
    let PmiDefinition::Dimension(dimension) = &mut ir.model.pmi[0].definition else {
        panic!("dimension");
    };
    dimension.nominal = Some(Dimension::Literal(
        PmiValue::new(10.0, PmiQuantity::Length).expect("finite length"),
    ));
    assert_errors(&mut ir, "", 0);

    ir.model.pmi[0].targets.push(unresolved("aspect"));
    assert_errors(&mut ir, "targets name no context definition", 1);

    ir.model.pmi[0].targets.pop();
    let other = crate::validate::design::fixture::id::<ProductDefinitionId>("definition", "other");
    ir.model
        .product_definitions
        .push(crate::products::ProductDefinition::new(
            other.clone(),
            crate::products::Storage::Embedded,
        ));
    ir.model.pmi[0]
        .targets
        .push(InstanceTarget::new(PmiTarget::Product { product: other }));
    assert_errors(&mut ir, "targets name more than one context definition", 1);
}

#[test]
fn a_general_dimension_on_a_feature_uses_the_scope_owner() {
    let mut ir = crate::validate::design::fixture::document();
    let mut dimension = PmiDimension::new(PmiDimensionKind::Size);
    dimension.tolerance = Some(Tolerance::General);
    ir.model.pmi.push(PmiAnnotation::new(
        pmi_id("feature"),
        vec![InstanceTarget::new(PmiTarget::Feature {
            feature: crate::validate::design::fixture::feature("fillet"),
        })],
        PmiDefinition::Dimension(dimension),
    ));
    assert_errors(
        &mut ir,
        "states no general tolerance rule for its quantity",
        1,
    );
    part_rule(&mut ir, uniform_linear());
    assert_errors(&mut ir, "", 0);
}

#[test]
fn a_curve_length_path_is_part_of_the_context() {
    let mut ir = crate::validate::design::fixture::document();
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
    assert_errors(&mut ir, "", 0);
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
    assert!(found[0].message.contains("(D61)"));
}

/// Under `Negated` the tolerance compares in the dimension's sign: the
/// parameter's mirrored, its lower and upper exchanged and negated (D61).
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
    assert!(found[0].message.contains("(D61)"));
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
        crate::codec_id!("step"),
        NonBlankString::new(name).expect("nonempty source name"),
    ))
}

fn point(x: f64, y: f64) -> FiniteVector<2> {
    FiniteVector::<2>::new([x, y]).expect("finite point")
}

fn display(anchors: Vec<FiniteVector<2>>, negated: Option<bool>) -> PresentationForm {
    PresentationForm::Dimension(DimensionDisplay {
        number_format: None,
        negated,
        line_directions: None,
        anchors,
        line_at: None,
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
fn an_admitted_frame_view_and_dimension_has_no_pmi_error() {
    let view = drawing("front", DrawingDefinition::View(Box::default()));
    let page = drawing("sheet", DrawingDefinition::Sheet(Sheet::default()));
    let view_id = view.id.clone();
    let page_id = page.id.clone();
    let mut located = PmiDimension::new(PmiDimensionKind::DirectedLocation);
    located.measured = Some(MeasuredIn::View(view_id.clone()));
    located.along = Some(MeasuredAlong::SheetX);
    located.first_side = NonZeroU32::new(1);
    let mut angular = PmiDimension::new(PmiDimensionKind::Angular);
    angular.angle_selection = Some(AngleSelection::Small);
    angular.measured = Some(MeasuredIn::Model);
    let mut width = PmiDimension::new(PmiDimensionKind::Linear);
    width.measured = Some(MeasuredIn::Sheet(page_id.clone()));
    width.along = Some(MeasuredAlong::SheetX);
    let mut ir = CadIr::empty();
    ir.model.pmi.push(PmiAnnotation::new(
        pmi_id("width"),
        Vec::new(),
        PmiDefinition::Dimension(width),
    ));
    ir.model.drawings.extend([view, page]);
    ir.model.pmi.push(PmiAnnotation::new(
        pmi_id("located"),
        vec![unresolved("a"), unresolved("b"), unresolved("c")],
        PmiDefinition::Dimension(located),
    ));
    ir.model.pmi.push(PmiAnnotation::new(
        pmi_id("angle"),
        Vec::new(),
        PmiDefinition::Dimension(angular),
    ));
    ir.model.pmi.push(PmiAnnotation::new(
        pmi_id("datum"),
        vec![InstanceTarget::new(PmiTarget::ViewElement {
            view: view_id,
            element: None,
        })],
        PmiDefinition::Datum {
            identification: None,
        },
    ));
    ir.model.pmi.push(shown(
        "plane",
        Some(Placement::plane(Transform::identity())),
        Some(display(vec![point(1.0, 2.0)], None)),
    ));
    ir.model.pmi.push(shown(
        "sheet",
        Some(Placement::Drawing {
            on: page_id,
            at: None,
            rotation: None,
        }),
        None,
    ));
    ir.model.pmi.push(PmiAnnotation::new(
        pmi_id("length"),
        Vec::new(),
        PmiDefinition::Dimension(PmiDimension::new(PmiDimensionKind::CurveLength {
            path: Vec::new(),
        })),
    ));
    ir.model.pmi.push(PmiAnnotation::new(
        pmi_id("area"),
        Vec::new(),
        PmiDefinition::Dimension(PmiDimension::new(PmiDimensionKind::Area {
            holes_excluded: Some(false),
        })),
    ));
    ir.model.pmi.push(PmiAnnotation::new(
        pmi_id("chamfer"),
        Vec::new(),
        PmiDefinition::Dimension(PmiDimension::new(PmiDimensionKind::Native(named(
            "chamfer",
        )))),
    ));
    assert_errors(&mut ir, "unused", 0);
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
        vec![target(Some(crate::design::selection::OccurrencePath(
            Vec::new(),
        )))],
        PmiDefinition::Datum {
            identification: None,
        },
    ));
    assert_errors(&mut ir, "states a path or a state", 1);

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
    assert_errors(&mut ir, "outside the view's curves", 1);
    let DrawingDefinition::View(curves) = &mut view.definition else {
        panic!("view");
    };
    curves.curves.push(crate::drawings::DrawingCurve {
        geometry: crate::drawings::DrawingCurveGeometry::Line {
            start: point(0.0, 0.0),
            end: point(1.0, 0.0),
        },
        visibility: Some(crate::drawings::CurveVisibility::Visible),
        displayed: None,
        source: Some(crate::drawings::CurveSource::Cosmetic),
    });
    ir.model.drawings[0] = view;
    assert_errors(&mut ir, "unused", 0);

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
    assert_errors(&mut ir, "names no view", 1);
}

#[test]
fn angle_selection_sheet_axis_and_measured_view_name_what_they_measure() {
    let mut size = PmiDimension::new(PmiDimensionKind::Size);
    size.angle_selection = Some(AngleSelection::Small);
    let mut ir = with_dimension(size);
    assert_errors(&mut ir, "not an angle", 1);

    let mut size = PmiDimension::new(PmiDimensionKind::Size);
    size.along = Some(MeasuredAlong::SheetY);
    let mut ir = with_dimension(size);
    assert_errors(&mut ir, "measures no view", 1);

    let mut size = PmiDimension::new(PmiDimensionKind::Size);
    size.measured = Some(MeasuredIn::View(
        DrawingId::mint("test:model:drawing#missing").expect("valid identity"),
    ));
    let mut ir = with_dimension(size);
    assert_errors(&mut ir, "names no view", 1);

    let front = drawing("front", DrawingDefinition::View(Box::default()));
    let page = drawing("sheet", DrawingDefinition::Sheet(Sheet::default()));
    for (named, along, message) in [
        (&front, MeasuredAlong::SheetX, "names no sheet"),
        (
            &page,
            MeasuredAlong::Direction(NonzeroVector::new([1.0, 0.0, 0.0]).expect("nonzero")),
            "model direction",
        ),
    ] {
        let mut size = PmiDimension::new(PmiDimensionKind::Size);
        size.measured = Some(MeasuredIn::Sheet(named.id.clone()));
        size.along = Some(along);
        let mut ir = with_dimension(size);
        ir.model.drawings.extend([front.clone(), page.clone()]);
        assert_errors(&mut ir, message, 1);
    }
}

#[test]
fn first_side_divides_only_a_kind_that_has_sides_and_stays_in_range() {
    let mut size = PmiDimension::new(PmiDimensionKind::Size);
    size.first_side = NonZeroU32::new(1);
    let mut ir = with_dimension(size);
    ir.model.pmi[0].targets = vec![unresolved("a"), unresolved("b")];
    assert_errors(&mut ir, "kind that has none", 1);

    let mut location = PmiDimension::new(PmiDimensionKind::Location);
    location.first_side = NonZeroU32::new(1);
    let mut ir = with_dimension(location);
    assert_errors(&mut ir, "target count", 1);

    let mut location = PmiDimension::new(PmiDimensionKind::DirectedLocation);
    location.first_side = NonZeroU32::new(1);
    let mut ir = with_dimension(location);
    ir.model.pmi[0].targets = vec![unresolved("a"), unresolved("b")];
    assert_errors(&mut ir, "side", 0);

    let mut ir = with_dimension(PmiDimension::new(PmiDimensionKind::Location));
    ir.model.pmi[0].targets = vec![unresolved("a"), unresolved("b")];
    assert_errors(&mut ir, "side", 0);
}

#[test]
fn a_marked_annotation_with_a_dangling_target_keeps_the_finding() {
    let mut ir = with_dimension(PmiDimension::new(PmiDimensionKind::Size));
    ir.model.pmi[0].targets = vec![InstanceTarget::new(PmiTarget::Face {
        face: crate::ids::FaceId::mint("test:model:face#missing").expect("valid identity"),
    })];
    ir.model.pmi[0].unstated = Some(crate::topology::Unstated::Members);
    assert_errors(&mut ir, "unresolved PMI target", 1);
}

#[test]
fn a_presentation_curve_and_asset_name_records() {
    let mut ir = crate::examples::unit_cube().expect("valid unit cube fixture");
    let curve = ir.geometry.curves[0].id.clone();
    let mut carried = Presentation::new(None, None, Vec::new());
    carried.curves = vec![curve];
    ir.model.pmi.push(PmiAnnotation::new(
        pmi_id("show"),
        Vec::new(),
        PmiDefinition::Presentation(carried),
    ));
    assert_errors(&mut ir, "unused", 0);

    let mut ir = CadIr::empty();
    let mut missing = Presentation::new(None, None, Vec::new());
    missing.curves = vec![CurveId::mint("test:geometry:curve#missing").expect("valid identity")];
    ir.model.pmi.push(PmiAnnotation::new(
        pmi_id("show"),
        Vec::new(),
        PmiDefinition::Presentation(missing),
    ));
    assert_errors(&mut ir, "names no curve", 1);

    let mut ir = CadIr::empty();
    let mut missing = Presentation::new(None, None, Vec::new());
    missing.assets =
        vec![crate::assets::AssetId::mint("test:model:asset#missing").expect("valid identity")];
    ir.model.pmi.push(PmiAnnotation::new(
        pmi_id("show"),
        Vec::new(),
        PmiDefinition::Presentation(missing),
    ));
    assert_errors(&mut ir, "names no asset", 1);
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
    assert_errors(&mut ir, "more than two anchors", 1);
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
    assert_errors(&mut ir, "angular dimension", 1);

    let mut ir = with_dimension(PmiDimension::new(PmiDimensionKind::Angular));
    let semantic = ir.model.pmi[0].id.clone();
    let mut presentation = Presentation::new(
        None,
        Some(Placement::plane(Transform::identity())),
        vec![semantic],
    );
    presentation.form = Some(PresentationForm::Dimension(DimensionDisplay {
        number_format: None,
        negated: None,
        line_directions: Some(crate::pmi::display::LineDirections {
            dimension_line: crate::scalar::Angle::new(0.0).expect("finite angle"),
            extension_lines: crate::scalar::Angle::new(1.0).expect("finite angle"),
        }),
        anchors: Vec::new(),
        line_at: None,
    }));
    ir.model.pmi.push(PmiAnnotation::new(
        pmi_id("show"),
        Vec::new(),
        PmiDefinition::Presentation(presentation),
    ));
    assert_errors(&mut ir, "angular dimension", 1);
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
    assert_errors(&mut ir, "not a proper rigid transform", 1);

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
    assert_errors(&mut ir, "no sheet, view, group, or clip", 1);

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
    assert_errors(&mut ir, "no sheet, view, group, or clip", 1);

    let mut ir = CadIr::empty();
    ir.model.pmi.push(shown(
        "show",
        None,
        Some(display(vec![point(1.0, 1.0)], None)),
    ));
    assert_errors(&mut ir, "gives no frame", 1);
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
    assert_errors(&mut ir, "form a cycle", 1);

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
    assert_errors(&mut ir, "names no presentation", 1);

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
    assert_errors(&mut ir, "states no frame", 1);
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
    let key = crate::codec_name!("step:flag");
    let value = crate::design::options::NativeOption::Bool(
        crate::design::dimension::Dimension::Literal(true),
    );
    annotation.native_options.insert(key.clone(), value.clone());
    annotation.source_settings.insert(key, value);
    ir.model.pmi.push(annotation);
    assert_errors(&mut ir, "both native_options and source_settings", 1);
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
    let misplaced = "is not a target of a geometric tolerance";
    let path = PmiDimensionKind::CurveLength {
        path: vec![on("size")],
    };
    for (annotation, fragment, count) in [
        (tolerance("on", vec![on("size")], Vec::new()), "", 0),
        (
            tolerance("on", vec![on("absent")], Vec::new()),
            "unresolved PMI target",
            1,
        ),
        (
            tolerance("on", vec![on("on")], Vec::new()),
            "unresolved PMI target",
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
        assert_errors(&mut ir, fragment, count);
    }
}

fn projection(end: Vec<InstanceTarget<PmiTarget>>) -> ToleranceProjection {
    ToleranceProjection {
        boundaries: Vec::new(),
        end,
        length: crate::scalar::PositiveLength::new(1.0).expect("positive"),
        offset: None,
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
            form: ToleranceZoneForm::Spherical,
            projections,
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
    *maximum_upper = crate::scalar::PositiveLength::new(0.05);
    modifiers.push(ToleranceModifier::MaximumMaterialRequirement);
    let value = cadmpeg_core::serde_erase::json::to_value(&annotation.definition).expect("write");
    assert!(value.get("magnitude").is_none());
    let read: PmiDefinition = cadmpeg_core::serde_erase::json::from_value(value).expect("read");
    assert_eq!(read, annotation.definition);
    ir.model.pmi = vec![annotation];
    assert_errors(&mut ir, "", 0);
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
        *maximum_upper = crate::scalar::PositiveLength::new(0.5);
        modifiers.push(modifier);
        let mut ir = CadIr::empty();
        ir.model.pmi = vec![annotation];
        assert_errors(&mut ir, "tolerance-zone constraints", errors);
    }
}

#[test]
fn a_projected_zone_is_a_modifier_or_a_projection() {
    let projections = || {
        let end = vec![InstanceTarget::new(PmiTarget::unresolved(
            crate::codec_id!("test"),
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
        assert_errors(&mut ir, "as a modifier and as a projection", errors);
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
        assert_errors(&mut document([dimension]), "theoretically exact", errors);
    }
}

#[test]
fn a_projected_zone_states_its_end_or_is_marked() {
    let mut ir = CadIr::empty();
    ir.model.pmi = vec![tolerance("t", Vec::new(), vec![projection(Vec::new())])];
    assert_errors(&mut ir, "projected zone states no end", 1);
    ir.model.pmi[0].unstated = Some(crate::topology::Unstated::Members);
    assert_errors(&mut ir, "", 0);
}

#[test]
fn a_datum_target_names_a_datum_and_is_placed_rigidly_in_one_definition() {
    let target = |datum: Option<&str>, placement, movable, on_product: bool, parts: usize| {
        let mut ir = crate::examples::unit_cube().expect("unit cube");
        crate::examples::add_document_root(&mut ir);
        for part in 1..parts {
            let id = format!("test:model:product-definition#part{part}");
            let definition = crate::products::ProductDefinition::new(
                ProductDefinitionId::mint(id).expect("valid identity"),
                crate::products::Storage::Embedded,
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
    let mut scaled = crate::transform::Transform::identity().affine_rows();
    scaled[0][0] = 2.0;
    let scaled = crate::transform::Transform::affine(scaled);
    let rigid = Some(crate::transform::Transform::identity());
    let moves = |direction| Some(Movable { direction });
    let up = crate::units::NonzeroVector::new([0.0, 0.0, 1.0]);
    assert_errors(&mut target(Some("datum"), rigid, moves(up), true, 2), "", 0);
    assert_errors(&mut target(None, rigid, moves(up), false, 1), "", 0);
    assert_errors(&mut target(None, None, moves(None), false, 2), "", 0);
    let mut not_datum = target(Some("target"), None, None, true, 1);
    assert_errors(&mut not_datum, "names no datum", 1);
    let mut not_rigid = target(None, scaled, None, true, 1);
    assert_errors(&mut not_rigid, "not a proper rigid transform", 1);
    let no_frame = "no one definition gives their frame";
    for mut ir in [
        target(None, rigid, None, false, 2),
        target(None, None, moves(up), false, 2),
    ] {
        assert_errors(&mut ir, no_frame, 1);
        ir.model.pmi[1].unstated = Some(crate::topology::Unstated::Members);
        assert_errors(&mut ir, "", 0);
    }
}
