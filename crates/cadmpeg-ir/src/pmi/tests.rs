// SPDX-License-Identifier: Apache-2.0

use cadmpeg_core::json;
use cadmpeg_core::serde_erase::json;
use std::num::NonZeroU32;

use super::modifiers::{DatumModifier, DefinedAreaUnit, ToleranceModifier};
use super::stated::StatedTolerance;
use super::{
    DatumReference, DatumTargetForm, DimensionModifier, FitStandard, GeometricToleranceKind,
    LimitsAndFits, PmiAnnotation, PmiDefinition, PmiDimension, PmiDimensionKind, PmiMagnitude,
    PmiQuantity, PmiTarget, PmiValue, Presentation,
};
use crate::design::dimension::Dimension;
use crate::design::ids::ParameterId;
use crate::design::names::NativeName;
use crate::design::parameter::{Deviations, Tolerance};
use crate::document::CadIr;
use crate::ids::PmiId;
use crate::report::check::Check;
use crate::scalar::{FiniteReal, Length, PositiveLength};
use crate::validate::validate_neutral;

fn named(text: &str) -> NativeName {
    NativeName::text(
        crate::codec_id!("test"),
        cadmpeg_core::text::NonBlankString::new(text).expect("a name"),
    )
}

fn length(value: f64) -> PmiValue {
    PmiValue::new(value, PmiQuantity::Length).expect("finite length")
}

fn real(value: f64) -> FiniteReal {
    FiniteReal::new(value).expect("finite value")
}

fn annotation(id: &str, definition: PmiDefinition) -> PmiAnnotation {
    PmiAnnotation::new(
        PmiId::mint(format!("test:model:pmi#{id}")).expect("valid identity"),
        Vec::new(),
        definition,
    )
}

fn pmi_findings(ir: &CadIr) -> usize {
    validate_neutral(ir)
        .expect("validate the neutral model")
        .findings
        .iter()
        .filter(|finding| finding.check == Check::Pmi)
        .count()
}

#[test]
fn datum_identifiers_and_target_forms_may_be_absent_but_not_blank() {
    let datum = json!({"kind": "datum"});
    let decoded = json::from_value::<PmiDefinition>(datum.clone()).expect("absent identification");
    assert_eq!(json::to_value(&decoded).expect("serialize"), datum);
    assert!(
        json::from_value::<PmiDefinition>(json!({"kind": "datum", "identification": " "})).is_err()
    );
    let target = json!({"kind": "datum_target", "basis": []});
    let decoded = json::from_value::<PmiDefinition>(target.clone()).expect("absent target form");
    assert_eq!(json::to_value(&decoded).expect("serialize"), target);
    assert!(json::from_value::<PmiDefinition>(
        json!({"kind": "datum_target", "basis": [], "form": {"kind": "native", "codec": "test", "value": {"kind": "text", "value": ""}}})
    )
    .is_err());
}

#[test]
fn fit_designations_refuse_blank_letters_and_grades() {
    for (letters, grade) in [("", "7"), ("H", " ")] {
        assert!(json::from_value::<LimitsAndFits>(json!({
            "form_variance": letters, "zone": "hole", "grade": grade
        }))
        .is_err());
    }
}

#[test]
fn datum_system_references_resolve_with_precedence() {
    let mut ir = CadIr::empty();
    let mut datum = annotation(
        "datum-a",
        PmiDefinition::Datum {
            identification: cadmpeg_core::text::NonBlankString::new("A"),
        },
    );
    datum.targets = vec![PmiTarget::unresolved(
        crate::codec_id!("step"),
        cadmpeg_core::text::NonBlankString::new("#10").expect("nonempty source identity"),
    )
    .into()];
    let datum_id = datum.id.clone();
    ir.model.pmi.push(datum);
    ir.model.pmi.push(annotation(
        "system",
        PmiDefinition::DatumSystem {
            references: vec![DatumReference {
                datum: datum_id,
                precedence: NonZeroU32::MIN,
                modifiers: Vec::new(),
            }],
        },
    ));
    ir.finalize();
    assert_eq!(pmi_findings(&ir), 0);
}

#[test]
fn a_unit_dimension_kind_states_its_kind_alone() {
    for (kind, name) in [
        (PmiDimensionKind::Size, "size"),
        (PmiDimensionKind::DirectedLocation, "directed_location"),
        (PmiDimensionKind::Linear, "linear"),
        (PmiDimensionKind::AngularSize, "angular_size"),
        (PmiDimensionKind::AngularLocation, "angular_location"),
        (PmiDimensionKind::Angular, "angular"),
        (PmiDimensionKind::Ordinate, "ordinate"),
        (PmiDimensionKind::Extent, "extent"),
    ] {
        let wire = json!({"kind": name});
        assert_eq!(json::to_value(&kind).expect("serialize"), wire);
        assert_eq!(
            json::from_value::<PmiDimensionKind>(wire).expect("the bare kind reads"),
            kind
        );
        for value in [serde_json::Value::Null, json!({})] {
            let error = json::from_value::<PmiDimensionKind>(json!({
                "kind": name, "value": value
            }))
            .expect_err("a stated value is a second spelling of the unit kind")
            .to_string();
            assert!(error.contains("unknown field `value`"), "{value}: {error}");
        }
    }
}

#[test]
fn datum_reference_wire_rejects_zero_precedence() {
    let error = json::from_value::<DatumReference>(json!({
        "datum": "test:model:pmi#datum-a",
        "precedence": 0,
        "modifiers": []
    }))
    .expect_err("zero is not a precedence")
    .to_string();
    assert!(error.contains("nonzero"), "{error}");
    let reference = json::from_value::<DatumReference>(json!({
        "datum": "test:model:pmi#0",
        "precedence": 1,
        "modifiers": []
    }))
    .expect("one is a precedence");
    assert_eq!(reference.precedence.get(), 1);
}

#[test]
fn a_dimension_nominal_is_a_literal_or_a_parameter_binding() {
    let mut dimension = PmiDimension::new(PmiDimensionKind::Size);
    dimension.nominal = Some(Dimension::Literal(length(12.0)));
    dimension.tolerance = Some(Tolerance::Deviations(Deviations {
        lower: real(-0.1),
        upper: real(0.2),
    }));
    dimension.decimals = Some(2);
    dimension.modifiers = [DimensionModifier::Statistical].into();
    let definition = PmiDefinition::Dimension(dimension);
    let wire = json!({
        "kind": "dimension",
        "dimension": {"kind": "size"},
        "nominal": {"kind": "literal", "value": {"value": 12.0, "quantity": "length"}},
        "tolerance": {"kind": "deviations", "value": {"lower": -0.1, "upper": 0.2}},
        "decimals": 2,
        "modifiers": [{"kind": "statistical"}]
    });
    assert_eq!(json::to_value(&definition).expect("serialize"), wire);
    assert_eq!(
        json::from_value::<PmiDefinition>(wire).expect("read"),
        definition
    );

    let bound = json!({
        "kind": "dimension",
        "dimension": {"kind": "angular"},
        "nominal": {"kind": "parameter", "value": "test:design:parameter#angle"},
        "modifiers": []
    });
    let read = json::from_value::<PmiDefinition>(bound.clone()).expect("a bound nominal");
    let PmiDefinition::Dimension(dimension) = &read else {
        panic!("a dimension");
    };
    assert_eq!(
        dimension.nominal,
        Some(Dimension::Parameter(
            ParameterId::mint("test:design:parameter#angle").expect("valid identity")
        ))
    );
    assert_eq!(dimension.literal_nominal(), None);
    assert_eq!(dimension.quantity(), Some(PmiQuantity::Angle));
    assert_eq!(json::to_value(&read).expect("serialize"), bound);

    for (field, value) in [
        ("nominal", serde_json::Value::Null),
        ("tolerance", serde_json::Value::Null),
        ("decimals", serde_json::Value::Null),
        ("decimals", json!(256)),
    ] {
        let mut rejected = bound.clone();
        rejected[field] = value;
        let error = json::from_value::<PmiDefinition>(rejected)
            .expect_err("an optional field states a value or is omitted")
            .to_string();
        assert!(error.contains(field), "{field}: {error}");
    }
    for deleted in ["lower_deviation", "limits_and_fits"] {
        let mut rejected = bound.clone();
        rejected[deleted] = json!({"value": -0.1, "quantity": "length"});
        assert!(json::from_value::<PmiDefinition>(rejected).is_err());
    }
}

#[test]
fn a_literal_nominal_whose_quantity_disagrees_with_its_kind_is_a_finding() {
    let angle = PmiValue::new(1.0, PmiQuantity::Angle).expect("finite angle");
    let mut size = PmiDimension::new(PmiDimensionKind::Size);
    size.nominal = Some(Dimension::Literal(angle));
    assert!(size.nominal_disagrees_with_kind());
    let mut other = PmiDimension::new(PmiDimensionKind::Native(named("ratio")));
    other.nominal = Some(Dimension::Literal(
        PmiValue::new(0.5, PmiQuantity::Ratio).expect("finite ratio"),
    ));
    assert!(!other.nominal_disagrees_with_kind());
    assert_eq!(other.quantity(), Some(PmiQuantity::Ratio));

    let mut ir = CadIr::empty();
    ir.model
        .pmi
        .push(annotation("size", PmiDefinition::Dimension(size)));
    ir.model
        .pmi
        .push(annotation("other", PmiDefinition::Dimension(other)));
    ir.finalize();
    assert_eq!(pmi_findings(&ir), 1);
}

#[test]
fn dimension_modifiers_read_into_their_set_from_any_list() {
    let with = |modifiers: serde_json::Value| json!({"dimension": {"kind": "size"}, "modifiers": modifiers});
    let read = |modifiers| {
        json::from_value::<PmiDimension>(with(modifiers))
            .expect("modifiers read")
            .modifiers
            .into_iter()
            .collect::<Vec<_>>()
    };
    let square = DimensionModifier::Native(named("square"));
    assert_eq!(
        read(json!([
            {"kind": "native", "codec": "test", "value": {"kind": "text", "value": "square"}},
            {"kind": "controlled_radius"},
            {"kind": "reference"},
            {"kind": "controlled_radius"}
        ])),
        [
            DimensionModifier::Reference,
            DimensionModifier::ControlledRadius,
            square.clone()
        ]
    );
    let mut dimension = PmiDimension::new(PmiDimensionKind::Size);
    dimension.modifiers = [square, DimensionModifier::Statistical].into();
    assert_eq!(
        json::to_value(&dimension).expect("serialize")["modifiers"],
        json!([{"kind": "statistical"}, {"kind": "native", "codec": "test", "value": {"kind": "text", "value": "square"}}])
    );
    assert!(json::from_value::<PmiDimension>(with(json!([
        {"kind": "statistical", "value": null}
    ])))
    .is_err());
}

#[test]
fn composite_tolerance_requires_a_matching_parent_and_no_cycle() {
    let make = |id: &str, characteristic, parent: Option<PmiId>| {
        annotation(
            id,
            PmiDefinition::GeometricTolerance {
                tolerance: characteristic,
                magnitude: Some(PmiMagnitude::new(length(0.1)).unwrap()),
                defined_unit: None,
                defined_area_unit: None,
                defined_area_second_unit: None,
                datum_system: None,
                modifiers: Vec::new(),
                displacement: None,
                maximum_upper: None,
                composite_of: parent,
                zones: Vec::new(),
            },
        )
    };
    let upper = make("upper", GeometricToleranceKind::Flatness, None);
    let lower = make(
        "lower",
        GeometricToleranceKind::Flatness,
        Some(upper.id.clone()),
    );
    let wire = json::to_value(&lower.definition).unwrap();
    assert_eq!(
        json::from_value::<PmiDefinition>(wire).unwrap(),
        lower.definition
    );
    let mut ir = CadIr::empty();
    ir.model.pmi = vec![upper, lower];
    assert_eq!(pmi_findings(&ir), 0);

    let PmiDefinition::GeometricTolerance { tolerance, .. } = &mut ir.model.pmi[1].definition
    else {
        panic!("unexpected branch")
    };
    *tolerance = GeometricToleranceKind::Position;
    assert_eq!(pmi_findings(&ir), 1);

    let lower_id = ir.model.pmi[1].id.clone();
    let PmiDefinition::GeometricTolerance { composite_of, .. } = &mut ir.model.pmi[0].definition
    else {
        panic!("unexpected branch")
    };
    *composite_of = Some(lower_id);
    let PmiDefinition::GeometricTolerance { tolerance, .. } = &mut ir.model.pmi[1].definition
    else {
        panic!("unexpected branch")
    };
    *tolerance = GeometricToleranceKind::Flatness;
    assert_eq!(pmi_findings(&ir), 2);

    let PmiDefinition::GeometricTolerance { composite_of, .. } = &mut ir.model.pmi[1].definition
    else {
        panic!("unexpected branch")
    };
    *composite_of = Some(PmiId::mint("test:model:pmi#missing").unwrap());
    assert_eq!(pmi_findings(&ir), 1);
}

#[test]
fn curve_target_resolves_against_the_curve_arena() {
    let mut ir = crate::examples::unit_cube().expect("valid unit cube fixture");
    let curve = ir.geometry.curves[0].id.clone();
    let mut dimension = PmiDimension::new(PmiDimensionKind::Size);
    dimension.nominal = Some(Dimension::Literal(length(1.0)));
    let mut value = annotation("curve-target", PmiDefinition::Dimension(dimension));
    value.targets = vec![PmiTarget::Curve { curve }.into()];
    ir.model.pmi.push(value);
    ir.finalize();
    assert_eq!(pmi_findings(&ir), 0);
}

#[test]
fn unresolved_semantic_reference_is_invalid() {
    let mut ir = CadIr::empty();
    ir.model.pmi.push(annotation(
        "graphic",
        PmiDefinition::Presentation(Presentation::new(
            None,
            None,
            vec![PmiId::mint("test:model:pmi#missing").expect("valid identity")],
        )),
    ));
    assert!(pmi_findings(&ir) > 0);
}

#[test]
fn datum_references_are_type_checked() {
    let mut ir = CadIr::empty();
    let mut dimension = PmiDimension::new(PmiDimensionKind::Size);
    dimension.nominal = Some(Dimension::Literal(length(1.0)));
    let dimension = annotation("dimension", PmiDefinition::Dimension(dimension));
    let dimension_id = dimension.id.clone();
    ir.model.pmi.push(dimension);
    ir.model.pmi.push(annotation(
        "system",
        PmiDefinition::DatumSystem {
            references: vec![DatumReference {
                datum: dimension_id.clone(),
                precedence: NonZeroU32::MIN,
                modifiers: Vec::new(),
            }],
        },
    ));
    ir.model.pmi.push(annotation(
        "tolerance",
        PmiDefinition::GeometricTolerance {
            tolerance: GeometricToleranceKind::Position,
            magnitude: Some(PmiMagnitude::new(length(0.1)).expect("nonnegative magnitude")),
            defined_unit: None,
            defined_area_unit: None,
            defined_area_second_unit: None,
            datum_system: Some(dimension_id),
            modifiers: Vec::new(),
            displacement: None,
            maximum_upper: None,
            composite_of: None,
            zones: Vec::new(),
        },
    ));
    assert!(pmi_findings(&ir) >= 2);
}

#[test]
fn a_geometric_tolerance_states_its_zone_fields_in_place() {
    let wire = json!({
        "kind": "geometric_tolerance",
        "tolerance": {"kind": "position"},
        "magnitude": {"value": 0.1, "quantity": "length"},
        "modifiers": [{"kind": "maximum_material_requirement"}],
        "displacement": -0.05,
        "maximum_upper": 0.3,
        "zones": [{"form": {"kind": "cylindrical_or_circular"}, "projections": []}]
    });
    let definition = json::from_value::<PmiDefinition>(wire.clone()).expect("read");
    assert_eq!(json::to_value(&definition).expect("serialize"), wire);
    for (field, value) in [
        ("maximum_upper", json!(0.0)),
        ("maximum_upper", serde_json::Value::Null),
        ("displacement", serde_json::Value::Null),
    ] {
        let mut rejected = wire.clone();
        rejected[field] = value;
        assert!(json::from_value::<PmiDefinition>(rejected).is_err());
    }
    let mut rejected = wire;
    rejected["constraints"] = json!({"zones": []});
    assert!(json::from_value::<PmiDefinition>(rejected).is_err());
}

#[test]
fn a_name_without_an_arm_states_its_codec_and_a_nonblank_text() {
    let name = named("square");
    let wire = json!({
        "kind": "native",
        "codec": "test",
        "value": {"kind": "text", "value": "square"}
    });
    assert_eq!(round_trip(&PmiDimensionKind::Native(name.clone())), wire);
    assert_eq!(round_trip(&DimensionModifier::Native(name.clone())), wire);
    assert_eq!(round_trip(&DatumTargetForm::Native(name.clone())), wire);
    assert_eq!(
        round_trip(&GeometricToleranceKind::Native(name.clone())),
        wire
    );
    assert_eq!(round_trip(&ToleranceModifier::Native(name.clone())), wire);
    assert_eq!(round_trip(&DatumModifier::Native(name.clone())), wire);
    assert_eq!(
        round_trip(&FitStandard::Native(Box::new(name.clone()))),
        wire
    );
    assert_eq!(round_trip(&DefinedAreaUnit::Native(name)), wire);
    for wire in [
        json!({"kind": "native", "value": "square"}),
        json!({"kind": "native", "codec": "test", "value": {"kind": "text", "value": " "}}),
        json!({"kind": "native", "value": {"kind": "text", "value": "square"}}),
    ] {
        assert!(json::from_value::<PmiDimensionKind>(wire.clone()).is_err());
        assert!(json::from_value::<ToleranceModifier>(wire.clone()).is_err());
        assert!(json::from_value::<FitStandard>(wire.clone()).is_err());
        assert!(json::from_value::<DatumModifier>(wire).is_err());
    }
}

#[test]
fn modifiers_have_their_ap242_names_and_typed_values() {
    for (modifier, wire) in [
        (
            ToleranceModifier::CommonZone,
            json!({"kind": "common_zone"}),
        ),
        (ToleranceModifier::CircleA, json!({"kind": "circle_a"})),
        (
            ToleranceModifier::ReferenceMinimaxFeatureWithoutConstraint,
            json!({"kind": "reference_minimax_feature_without_constraint"}),
        ),
        (
            ToleranceModifier::ProjectedZone { length: None },
            json!({"kind": "projected_zone"}),
        ),
        (
            ToleranceModifier::ProjectedZone {
                length: PositiveLength::new(12.0),
            },
            json!({"kind": "projected_zone", "length": 12.0}),
        ),
    ] {
        assert_eq!(round_trip(&modifier), wire);
    }
    let length = |value| PositiveLength::new(value).expect("a positive length");
    for (modifier, wire) in [
        (
            DatumModifier::DegreeOfFreedomConstraintX,
            json!({"kind": "degree_of_freedom_constraint_x"}),
        ),
        (
            DatumModifier::CircularOrCylindrical {
                diameter: length(10.5),
            },
            json!({"kind": "circular_or_cylindrical", "diameter": 10.5}),
        ),
        (
            DatumModifier::Distance {
                distance: Length::new(-2.0).expect("a length"),
            },
            json!({"kind": "distance", "distance": -2.0}),
        ),
        (
            DatumModifier::Projected {
                length: length(8.0),
            },
            json!({"kind": "projected", "length": 8.0}),
        ),
        (
            DatumModifier::Spherical {
                diameter: length(4.0),
            },
            json!({"kind": "spherical", "diameter": 4.0}),
        ),
    ] {
        assert_eq!(round_trip(&modifier), wire);
    }
    for refused in [
        json!({"kind": "projected", "length": 0.0}),
        json!({"kind": "spherical"}),
        json!({"kind": "line", "value": null}),
        json!("maximum_material_requirement"),
    ] {
        assert!(json::from_value::<DatumModifier>(refused).is_err());
    }
    assert!(json::from_value::<ToleranceModifier>(
        json!({"kind": "projected_zone", "length": null})
    )
    .is_err());
    assert!(json::from_value::<ToleranceModifier>(json!({"kind": "spherical"})).is_err());
    for kind in [
        "circular",
        "cylindrical",
        "rectangular",
        "spherical",
        "square",
    ] {
        assert!(json::from_value::<DefinedAreaUnit>(json!({"kind": kind})).is_ok());
        assert!(
            json::from_value::<DefinedAreaUnit>(json!({"kind": kind, "diameter": 1.0})).is_err()
        );
    }
}

#[test]
fn pmi_magnitude_admission_keeps_signed_dimensions_and_zero_angles() {
    let negative = length(-1.0);
    assert_eq!(
        PmiValue::from_parts(real(-1.0), PmiQuantity::Length),
        negative
    );
    assert!(PmiMagnitude::new(negative).is_none());
    assert!(PmiValue::new(f64::INFINITY, PmiQuantity::Length).is_none());
    let zero = PmiMagnitude::new(PmiValue::new(0.0, PmiQuantity::Angle).expect("zero angle"))
        .expect("zero magnitude");
    assert_eq!(
        PmiMagnitude::from_parts(crate::scalar::NonNegativeReal::ZERO, PmiQuantity::Angle),
        zero
    );
    let wire = json::to_string(&zero).expect("serialize");
    assert_eq!(wire, r#"{"value":0.0,"quantity":"angle"}"#);
    assert_eq!(
        serde_json::from_str::<PmiMagnitude>(&wire).expect("deserialize"),
        zero
    );
    let error = serde_json::from_str::<PmiMagnitude>(r#"{"value":-1.0,"quantity":"length"}"#)
        .expect_err("negative magnitude");
    assert!(error.to_string().contains("magnitude"));
}

#[test]
fn an_unresolved_target_keeps_a_nonblank_source_name() {
    let wire = json!({
        "kind": "unresolved",
        "native": {"codec": "step", "value": {"kind": "text", "value": "#42"}}
    });
    let value: PmiTarget = json::from_value(wire.clone()).expect("nonempty source name");
    assert_eq!(value.unresolved_text(), Some("#42"));
    assert_eq!(json::to_value(&value).expect("serialize"), wire);
    assert!(json::from_value::<PmiTarget>(json!({
        "kind": "unresolved",
        "native": {"codec": "step", "value": {"kind": "text", "value": " "}}
    }))
    .is_err());
}

fn round_trip<T>(value: &T) -> serde_json::Value
where
    T: serde::Serialize + serde::de::DeserializeOwned + PartialEq + std::fmt::Debug,
{
    let wire = json::to_value(value).expect("serialize");
    assert_eq!(&json::from_value::<T>(wire.clone()).expect("read"), value);
    wire
}

#[test]
fn curve_length_and_area_state_their_members_beside_kind() {
    let empty = PmiDimensionKind::CurveLength { path: Vec::new() };
    assert_eq!(
        round_trip(&empty),
        json!({"kind": "curve_length", "path": []})
    );
    assert!(json::from_value::<PmiDimensionKind>(json!({"kind": "curve_length"})).is_err());
    assert!(
        json::from_value::<PmiDimensionKind>(json!({"kind": "curve_length", "path": null}))
            .is_err()
    );
    let path = PmiDimensionKind::CurveLength {
        path: vec![crate::references::InstanceTarget::new(
            PmiTarget::unresolved(
                crate::codec_id!("step"),
                cadmpeg_core::text::NonBlankString::new("#12").expect("nonempty source name"),
            ),
        )],
    };
    let wire = round_trip(&path);
    assert_eq!(wire["path"][0]["entity"]["kind"], "unresolved");

    let unstated = PmiDimensionKind::Area {
        holes_excluded: None,
    };
    assert_eq!(round_trip(&unstated), json!({"kind": "area"}));
    let excluded = PmiDimensionKind::Area {
        holes_excluded: Some(true),
    };
    assert_eq!(round_trip(&excluded)["holes_excluded"], json!(true));
}

#[test]
fn stated_limits_and_deviations_admit_one_tolerance() {
    let limits = |lower, upper| StatedTolerance::Limits {
        lower: length(lower),
        upper: length(upper),
    };
    let deviations = |lower, upper| StatedTolerance::Deviations {
        lower: length(lower),
        upper: length(upper),
    };
    let tolerance = |nominal: Option<f64>, stated| {
        PmiDimension::admit(PmiDimensionKind::Linear, nominal.map(length), Some(stated))
            .map(|dimension| dimension.tolerance)
    };
    let expected = |lower, upper| {
        Ok(Some(Tolerance::Deviations(Deviations {
            lower: real(lower),
            upper: real(upper),
        })))
    };
    assert_eq!(
        tolerance(Some(10.0), limits(10.1, 10.3)),
        expected(0.1, 0.3)
    );
    assert_eq!(
        tolerance(Some(10.0), deviations(-0.1, 0.3)),
        expected(-0.1, 0.3)
    );
    assert_eq!(
        tolerance(Some(10.0), deviations(0.3, -0.1)),
        expected(-0.1, 0.3)
    );
    for (nominal, stated) in [
        (Some(10.0), limits(10.1, 10.1)),
        (Some(10.0), deviations(0.1, 0.1)),
        (None, limits(10.1, 10.3)),
    ] {
        assert_eq!(tolerance(nominal, stated), Ok(None));
    }
    assert_eq!(
        tolerance(Some(10.0), limits(10.3, 10.1)),
        Err("dimension lower limit exceeds its upper limit")
    );
    let angle = PmiValue::new(0.1, PmiQuantity::Angle).expect("finite angle");
    for (kind, nominal, stated, reason) in [
        (
            PmiDimensionKind::Linear,
            Some(angle),
            None,
            "dimension nominal quantity disagrees with its kind",
        ),
        (
            PmiDimensionKind::Linear,
            None,
            Some(StatedTolerance::Limits {
                lower: length(1.0),
                upper: angle,
            }),
            "dimension tolerance quantities disagree",
        ),
        (
            PmiDimensionKind::Native(named("span")),
            Some(angle),
            Some(deviations(-0.1, 0.1)),
            "dimension tolerance quantity disagrees with its kind or nominal",
        ),
    ] {
        assert_eq!(PmiDimension::admit(kind, nominal, stated), Err(reason));
    }
}
