//! The feature-input scalar that a parameter takes.

use super::super::bind_parameter_scalars;
use crate::design_read::nodes::Role;
use crate::design_read::parameters::{Parameter, ParameterValue};
use crate::records::{ArchiveParameterClass, FeatureInputLane};
use crate::test_support::records::{boss, dimension_lane, feature_node, input_class};
use cadmpeg_ir::scalar::{Angle, Length};
use cadmpeg_test_support::ids::mint;

fn bound(value: ParameterValue, lanes: &[FeatureInputLane]) -> Parameter {
    let node = feature_node(
        mint("sldprt:model:feature#boss"),
        None,
        "feature",
        Role::Other,
    );
    let mut parameters = [Parameter {
        id: mint("sldprt:model:parameter#d1"),
        owner: Some(node.id.clone()),
        ordinal: 0,
        name: "D1".into(),
        expression: String::new(),
        display: None,
        value: Some(value),
        dependencies: Vec::new(),
        properties: std::collections::BTreeMap::new(),
        pmi: None,
        native_ref: None,
    }];
    bind_parameter_scalars(&mut parameters, &[node], &[boss()], lanes).unwrap();
    let [parameter] = parameters;
    parameter
}

fn typed(value: f64, class: Option<ArchiveParameterClass>) -> FeatureInputLane {
    let mut lane = dimension_lane("0", value);
    lane.scalars[0].archive_class = class;
    lane
}

#[test]
fn a_bare_number_shows_an_angle_in_degrees() {
    let angle = Some(ArchiveParameterClass::Angle);
    let quarter = typed(std::f64::consts::FRAC_PI_2, angle);
    let read = bound(ParameterValue::Integer(90), &[quarter]);
    let value = Angle::new(std::f64::consts::FRAC_PI_2).map(ParameterValue::Angle);
    assert_eq!(
        (read.native_ref.as_deref(), read.value),
        (Some("scalar-0"), value)
    );
    for shown in [ParameterValue::Integer(1), ParameterValue::Boolean(true)] {
        assert_eq!(
            bound(shown.clone(), &[typed(0.001, angle)]).native_ref,
            None
        );
        let degree = typed(1.0_f64.to_radians(), angle);
        assert!(bound(shown, &[degree]).native_ref.is_some());
    }
}

#[test]
fn a_declared_parameter_class_gives_the_unit_of_a_scalar() {
    let mut lane = typed(0.01, None);
    let class = input_class("class", "0", 80, "moLengthParameter_c");
    lane.classes.push(class);
    let read = bound(ParameterValue::Integer(10), &[lane]);
    assert_eq!(read.value, Length::new(10.0).map(ParameterValue::Length));
}

#[test]
fn streams_that_give_two_values_bind_neither() {
    let value = || ParameterValue::Length(Length::new(3.0).unwrap());
    let [mut first, mut second] = [("0", 0.01), ("1", 0.02)].map(|(id, at)| dimension_lane(id, at));
    (first.configuration, second.configuration) = (None, None);
    for lanes in [[first.clone(), second.clone()], [second, first.clone()]] {
        let read = bound(value(), &lanes);
        assert_eq!((read.native_ref, read.value), (None, Some(value())));
    }
    let read = bound(value(), &[first.clone(), first]);
    assert_eq!(read.native_ref.as_deref(), Some("scalar-0"));
}
