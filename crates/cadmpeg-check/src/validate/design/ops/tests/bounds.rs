// SPDX-License-Identifier: Apache-2.0

use std::f64::consts::TAU;

use cadmpeg_ir::test_support::design::{id, parameter};

use super::super::super::fixture::{assert_no_finding, assert_warning, design_findings};
use super::{named, positive, sketch_pick, solid, sweep, unread, with};
use cadmpeg_ir::design::configuration::{
    DesignConfiguration, FeatureStateOverride, ParameterOverride,
};
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::ops::shared::{Limit, RadialDimension, Span};
use cadmpeg_ir::design::ops::swept::{PathExtent, Primitive, PrimitiveShape, Revolve, SweepGuide};
use cadmpeg_ir::design::parameter::ParameterValue;
use cadmpeg_ir::design::units::{Quantity, ValueKind};
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::report::Severity;
use cadmpeg_ir::scalar::{Angle, FiniteReal, Fraction, NonNegativeLength};

const ERROR_RULE: &str = "design.bounded-value";
const WARNING_RULE: &str = "design.cached-values-parameters-dimensions-bind";
const ANGLE: &str = "primitive angle";
const RADII: &str = "PrimitiveShape::Cone has both radii zero";

fn cone(angle: Dimension<Angle>, top: Dimension<NonNegativeLength>) -> FeatureOperation {
    let bottom = Dimension::Literal(NonNegativeLength::new(0.0).unwrap());
    FeatureOperation::Primitive(Box::new(Primitive::new(
        PrimitiveShape::Cone {
            radii: [
                Some(RadialDimension::Radius(bottom)),
                Some(RadialDimension::Radius(top)),
            ],
            height: Some(Dimension::Literal(positive(1.0))),
            angle: Some(angle),
        },
        solid(),
    )))
}

fn literal_angle(value: f64) -> Dimension<Angle> {
    Dimension::Literal(Angle::new(value).unwrap())
}

fn literal_radius(value: f64) -> Dimension<NonNegativeLength> {
    Dimension::Literal(NonNegativeLength::new(value).unwrap())
}

fn number(value: f64) -> ParameterValue {
    ParameterValue::Number(FiniteReal::new(value).unwrap())
}

fn bound(operation: FeatureOperation, key: &str, quantity: Quantity, value: Option<f64>) -> CadIr {
    let mut ir = with(operation);
    let mut cached = parameter(key, ValueKind::Quantity(quantity));
    cached.value = value.map(number);
    ir.design.parameters.push(cached);
    ir
}

fn rule_for(severity: Severity) -> &'static str {
    match severity {
        Severity::Warning => WARNING_RULE,
        _ => ERROR_RULE,
    }
}

fn found(ir: &CadIr, severity: Severity, fragment: &str) -> Vec<(Option<String>, String)> {
    let rule = rule_for(severity);
    design_findings(ir)
        .into_iter()
        .filter(|finding| {
            finding.severity == severity
                && finding.rule.as_str() == rule
                && finding.message.contains(fragment)
        })
        .map(|finding| (finding.entity, finding.message))
        .collect()
}

fn in_configuration(key: &str) -> String {
    format!("in configuration test:design:configuration#{key}, by the cached values")
}

#[test]
fn a_bound_on_a_cached_value_is_a_warning_in_each_configuration() {
    let angle = Dimension::Parameter(id("parameter", "angle"));
    let ir = bound(
        cone(angle.clone(), literal_radius(1.0)),
        "angle",
        Quantity::ANGLE,
        Some(7.0),
    );
    let warnings = found(&ir, Severity::Warning, ANGLE);
    assert_eq!(warnings.len(), 2, "{warnings:#?}");
    for key in ["base", "large"] {
        assert!(
            warnings.iter().any(|(entity, message)| entity.as_deref()
                == Some("test:design:feature#extrude")
                && message.starts_with("primitive angle 7 lies outside (0, 2π]")
                && message.contains(&in_configuration(key))),
            "{warnings:#?}"
        );
    }
    assert!(found(&ir, Severity::Error, ANGLE).is_empty());

    let at_bound = bound(
        cone(angle.clone(), literal_radius(1.0)),
        "angle",
        Quantity::ANGLE,
        Some(TAU),
    );
    assert!(design_findings(&at_bound).iter().all(|finding| {
        finding.rule.as_str() != WARNING_RULE && finding.rule.as_str() != ERROR_RULE
    }));
    let unstated = bound(
        cone(angle, literal_radius(1.0)),
        "angle",
        Quantity::ANGLE,
        None,
    );
    assert!(design_findings(&unstated).iter().all(|finding| {
        finding.rule.as_str() != WARNING_RULE && finding.rule.as_str() != ERROR_RULE
    }));

    let literal = with(cone(literal_angle(7.0), literal_radius(1.0)));
    assert_eq!(found(&literal, Severity::Error, ANGLE).len(), 1);
    assert!(found(&literal, Severity::Warning, ANGLE).is_empty());
}

#[test]
fn a_negated_dimension_reads_its_cache_with_the_opposite_sign() {
    let negated = Dimension::Negated(id("parameter", "angle"));
    let breaks = bound(
        cone(negated.clone(), literal_radius(1.0)),
        "angle",
        Quantity::ANGLE,
        Some(1.0),
    );
    assert_eq!(
        found(
            &breaks,
            Severity::Warning,
            "primitive angle -1 lies outside"
        )
        .len(),
        2
    );
    let holds = bound(
        cone(negated, literal_radius(1.0)),
        "angle",
        Quantity::ANGLE,
        Some(-1.0),
    );
    assert!(design_findings(&holds).iter().all(|finding| {
        finding.rule.as_str() != WARNING_RULE && finding.rule.as_str() != ERROR_RULE
    }));
}

fn large_configuration(ir: &mut CadIr) -> &mut DesignConfiguration {
    ir.design
        .configurations
        .iter_mut()
        .find(|configuration| configuration.id.as_str().ends_with("#large"))
        .unwrap()
}

#[test]
fn a_configuration_reads_the_cache_its_override_states() {
    let mut ir = bound(
        cone(
            Dimension::Parameter(id("parameter", "angle")),
            literal_radius(1.0),
        ),
        "angle",
        Quantity::ANGLE,
        Some(TAU),
    );
    large_configuration(&mut ir).overrides.parameters.insert(
        id("parameter", "angle"),
        ParameterOverride {
            value: Some(number(7.0)),
            ..ParameterOverride::new()
        },
    );
    let warnings = found(&ir, Severity::Warning, ANGLE);
    assert_eq!(warnings.len(), 1, "{warnings:#?}");
    assert!(warnings[0].1.contains(&in_configuration("large")));
}

#[test]
fn a_definition_is_read_in_the_configurations_where_it_is_in_force() {
    let mut ir = bound(
        cone(
            Dimension::Parameter(id("parameter", "angle")),
            literal_radius(1.0),
        ),
        "angle",
        Quantity::ANGLE,
        Some(7.0),
    );
    let mut definition = ir.design.features[0].definition.clone();
    definition.operation = cone(literal_angle(1.0), literal_radius(1.0));
    large_configuration(&mut ir).overrides.features.insert(
        id("feature", "extrude"),
        FeatureStateOverride {
            definition: Some(definition),
            ..FeatureStateOverride::new()
        },
    );
    let warnings = found(&ir, Severity::Warning, ANGLE);
    assert_eq!(warnings.len(), 1, "{warnings:#?}");
    assert!(warnings[0].1.contains(&in_configuration("base")));
}

#[test]
fn a_bound_over_two_values_reads_the_literal_and_the_cache() {
    let top = Dimension::Parameter(id("parameter", "top"));
    let ir = bound(
        cone(literal_angle(1.0), top.clone()),
        "top",
        Quantity::LENGTH,
        Some(0.0),
    );
    assert_eq!(found(&ir, Severity::Warning, RADII).len(), 2);
    assert!(found(&ir, Severity::Error, RADII).is_empty());
    let holds = bound(
        cone(literal_angle(1.0), top),
        "top",
        Quantity::LENGTH,
        Some(0.5),
    );
    assert!(design_findings(&holds).iter().all(|finding| {
        finding.rule.as_str() != WARNING_RULE && finding.rule.as_str() != ERROR_RULE
    }));
    let literal = with(cone(literal_angle(1.0), literal_radius(0.0)));
    assert_eq!(found(&literal, Severity::Error, RADII).len(), 1);
}

#[test]
fn the_angles_of_a_revolve_sum_to_at_most_a_full_turn() {
    let turned = |start: Limit<Angle>, end: Limit<Angle>| {
        with(FeatureOperation::Revolve(Box::new(Revolve {
            span: Some(Span::Between {
                start: Box::new(start),
                end: Box::new(end),
            }),
            ..Revolve::new(named(vec![sketch_pick()]), solid())
        })))
    };
    let degrees = |value: f64| Limit::Amount(literal_angle(value.to_radians()));
    let past = |start, end| {
        found(
            &turned(start, end),
            Severity::Error,
            "a span is at most 2π in total",
        )
        .len()
    };
    assert_eq!(past(degrees(300.0), degrees(60.0)), 0);
    assert_eq!(past(Limit::AtOrigin, degrees(360.0)), 0);
    assert_eq!(past(degrees(400.0), degrees(-100.0)), 0);
    let rounded = TAU + cadmpeg_ir::units::Tolerances::default().angular.get() / 2.0;
    assert_eq!(
        past(Limit::AtOrigin, Limit::Amount(literal_angle(rounded))),
        0
    );
    assert_eq!(past(degrees(300.0), degrees(61.0)), 1);
    assert_eq!(past(degrees(-300.0), degrees(-61.0)), 1);
    assert_eq!(past(Limit::AtOrigin, degrees(361.0)), 1);
    assert_eq!(past(degrees(361.0), Limit::ThroughAll), 0);
}

#[test]
fn a_parameter_runs_a_sweep_past_the_end_of_its_path() {
    const ADMISSION: &str = "design.dimension-binds-cached-value-does-not";
    let extent = || PathExtent {
        along: Some(Dimension::Parameter(id("parameter", "along"))),
        against: Some(Dimension::Literal(Fraction::ZERO)),
        ..PathExtent::new()
    };
    let mut guided = sweep(PathExtent::new());
    if let FeatureOperation::Sweep(sweep) = &mut guided {
        sweep.guides.push(SweepGuide {
            extent: Some(extent()),
            ..SweepGuide::new(unread())
        });
    }
    for operation in [sweep(extent()), guided] {
        let past = bound(operation.clone(), "along", Quantity::REAL, Some(1.5));
        for rule in [ADMISSION, ERROR_RULE, WARNING_RULE] {
            assert_no_finding(&past, rule);
        }
        let before = bound(operation, "along", Quantity::REAL, Some(-0.5));
        assert_warning(&before, ADMISSION);
    }
}
