// SPDX-License-Identifier: Apache-2.0

use super::modifiers::{DatumModifier, DefinedAreaUnit, ToleranceModifier};
use super::stated::StatedTolerance;
use super::{
    DatumTargetForm, DimensionModifier, GeometricToleranceKind, PmiDefinition, PmiDimension,
    PmiDimensionKind, PmiMagnitude, PmiQuantity, PmiTarget, PmiValue,
};
use crate::design::dimension::Dimension;
use crate::design::ids::ParameterId;
use crate::design::options::NativeOption;
use crate::design::parameter::DesignParameter;
use crate::design::parameter::FitStandard;
use crate::design::parameter::{Deviations, Tolerance};
use crate::design::units::{Area, Quantity, ValueKind};
use crate::scalar::{FiniteReal, Length, PositiveLength};
use crate::test_support::pmi::{length, named};
use cadmpeg_core::json;
use cadmpeg_core::serde_erase::json;

fn real(value: f64) -> FiniteReal {
    FiniteReal::new(value).expect("finite value")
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

#[test]
fn area_option_preserves_area_quantity() {
    let measured = NativeOption::measured(PmiValue::from_parts(
        FiniteReal::new(25.0).unwrap(),
        PmiQuantity::Area,
    ));
    assert_eq!(
        measured,
        NativeOption::Area(Dimension::Literal(Area::new(25.0).unwrap()))
    );
    let parameter = DesignParameter {
        kind: Some(ValueKind::Quantity(Quantity::AREA)),
        ..DesignParameter::new(
            crate::design::ids::ParameterId::mint("test:design:parameter#area").unwrap(),
            crate::ids::ProductDefinitionId::mint("test:model:product-definition#part").unwrap(),
            crate::design::parameter::ParameterDefinition::Unset,
        )
    };
    assert_eq!(
        NativeOption::of_parameter(&parameter),
        Some(NativeOption::Area(Dimension::Parameter(parameter.id)))
    );
}
