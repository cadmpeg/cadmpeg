// SPDX-License-Identifier: Apache-2.0

use super::{complete_incidences, CurveWrapper};
use crate::families::b5::graph::controls::B5EdgeTerminalControl;
use crate::families::b5::graph::{
    B5Edge, B5IncidenceLane, B5ParameterIncidence, B5Pcurve, B5PcurveParameterization, B5Record,
};
use crate::test_support::test_b5;
use std::collections::{BTreeMap, HashMap};

const FIRST: u32 = 20;
const SECOND: u32 = 21;
const WRAPPER: u32 = 30;

fn scalars(values: &[f64]) -> Vec<u8> {
    values
        .iter()
        .flat_map(|value| value.to_le_bytes())
        .collect()
}

fn wrapper(form: u8, body: &[u8]) -> B5Record {
    let mut payload = vec![0x82, 0x80 + 20, 0x80 + 21, 0x81, form];
    payload.extend_from_slice(body);
    payload.push(0x01);
    B5Record {
        offset: 0,
        family: 0xb5,
        class: 0x25,
        object_id: WRAPPER,
        payload,
    }
}

fn sampled(curve: &[f64], second: &[f64]) -> B5Record {
    let mut body = scalars(&[2.0, 6.0, 1e-3, 0.0, 9.0]);
    body.push(0x80 + u8::try_from(curve.len()).expect("small sample count"));
    body.extend(scalars(curve));
    body.extend(scalars(second));
    body.extend(scalars(&[2.0, 6.0, 1e-3]));
    wrapper(0x15, &body)
}

fn second_at(record: &B5Record, parameter: f64) -> f64 {
    let wrapper = CurveWrapper::parse(record).expect("complete wrapper");
    assert_eq!(wrapper.first, FIRST);
    let (second, map) = wrapper.second.expect("two pcurves");
    assert_eq!(second, SECOND);
    map.at(parameter)
}

#[test]
fn each_wrapper_form_states_the_parameter_of_its_second_pcurve() {
    let same = wrapper(0x05, &scalars(&[2.0, 6.0, 1e-3, 2.0, 6.0, 1e-3]));
    assert!((second_at(&same, 3.0) - 3.0).abs() < 1e-12);

    let shifted = wrapper(
        0x09,
        &scalars(&[2.0, 6.0, 1e-3, 10.0, 14.0, 2.0, 6.0, 1e-3]),
    );
    assert!((second_at(&shifted, 3.0) - 11.0).abs() < 1e-12);

    let reversed = wrapper(
        0x0d,
        &scalars(&[2.0, 6.0, 1e-3, -3.0, -1.0, -2.0, 0.0, 2.0, 6.0, 1e-3]),
    );
    assert!((second_at(&reversed, 3.0) + 1.5).abs() < 1e-12);

    let table = sampled(&[2.0, 4.0, 6.0], &[0.0, 1.0, 9.0]);
    for (parameter, expected) in [(2.0, 0.0), (3.0, 0.5), (4.0, 1.0), (5.0, 5.0), (6.0, 9.0)] {
        assert!((second_at(&table, parameter) - expected).abs() < 1e-12);
    }
}

#[test]
fn a_wrapper_station_inside_the_tolerance_is_the_end_of_the_second_pcurve() {
    let shifted = wrapper(
        0x09,
        &scalars(&[2.0, 6.0, 1e-3, 10.0, 14.0, 2.0, 6.0, 1e-3]),
    );
    assert_eq!(second_at(&shifted, 6.0 + 1e-4).to_bits(), 14.0f64.to_bits());
    assert!((second_at(&shifted, 7.0) - 15.0).abs() < 1e-12);
}

#[test]
fn an_incomplete_wrapper_states_no_map() {
    let mut cut = sampled(&[2.0, 4.0, 6.0], &[0.0, 1.0, 9.0]);
    cut.payload.pop();
    assert!(CurveWrapper::parse(&cut).is_none());
    assert!(CurveWrapper::parse(&sampled(&[2.0, 2.0, 6.0], &[0.0, 1.0, 9.0])).is_none());
    let flat = wrapper(
        0x0d,
        &scalars(&[2.0, 6.0, 1e-3, -3.0, -1.0, 0.0, 0.0, 2.0, 6.0, 1e-3]),
    );
    assert!(CurveWrapper::parse(&flat).is_none());
}

fn completed(
    record: &B5Record,
    lanes: &[(u32, f64, u32)],
    pcurves: &BTreeMap<u32, B5Pcurve>,
) -> Vec<(u32, f64, u32)> {
    let edges = BTreeMap::from([(
        40,
        B5Edge {
            object_id: 40,
            support: WRAPPER,
            vertices: [1, 2],
            parameter_incidences: [50, 50],
            terminal_control: B5EdgeTerminalControl::Control21,
        },
    )]);
    let lanes = lanes
        .iter()
        .map(|&(curve, parameter, control)| B5IncidenceLane {
            curve,
            parameter: test_b5::finite(parameter),
            control,
        })
        .collect();
    let mut incidences = BTreeMap::from([(
        50,
        B5ParameterIncidence {
            object_id: 50,
            lanes,
        },
    )]);
    let by_id = HashMap::from([(WRAPPER, record)]);
    complete_incidences(&edges, &by_id, pcurves, &mut incidences);
    incidences[&50]
        .lanes
        .iter()
        .map(|lane| (lane.curve, lane.parameter.get(), lane.control))
        .collect()
}

#[test]
fn the_wrapper_lane_of_an_incidence_places_both_pcurves() {
    let shifted = wrapper(
        0x09,
        &scalars(&[2.0, 6.0, 1e-3, 10.0, 14.0, 2.0, 6.0, 1e-3]),
    );
    let none = BTreeMap::new();
    assert_eq!(
        completed(&shifted, &[(WRAPPER, 3.0, 1)], &none),
        [(WRAPPER, 3.0, 1), (FIRST, 3.0, 1), (SECOND, 11.0, 1)]
    );
    assert_eq!(
        completed(&shifted, &[(SECOND, 11.5, 1), (WRAPPER, 3.0, 1)], &none),
        [(SECOND, 11.5, 1), (WRAPPER, 3.0, 1), (FIRST, 3.0, 1)]
    );
    assert_eq!(completed(&shifted, &[(77, 3.0, 1)], &none), [(77, 3.0, 1)]);
}

#[test]
fn an_added_station_of_an_arc_pcurve_counts_from_its_origin_knot() {
    let pcurve = |object_id| B5Pcurve {
        object_id,
        surface: 3,
        degree: 1,
        distinct_knots: test_b5::finite_lane(&[1.0, 2.0, 20.0]),
        multiplicities: vec![2, 1, 2],
        control_points: Vec::new(),
        weights: None,
        parameter_range: None,
        parameterization: B5PcurveParameterization::Arcs { origin: 1 },
        class_21_suffix_scalar: None,
        lifted_endpoints: None,
    };
    let shifted = wrapper(
        0x09,
        &scalars(&[2.0, 6.0, 1e-3, 10.0, 14.0, 2.0, 6.0, 1e-3]),
    );
    let pcurves = BTreeMap::from([(FIRST, pcurve(FIRST)), (SECOND, pcurve(SECOND))]);
    assert_eq!(
        completed(&shifted, &[(WRAPPER, 1.0, 1)], &pcurves),
        [(WRAPPER, 1.0, 1), (FIRST, 1.0, 1), (SECOND, 9.0, 1)]
    );
}

#[test]
fn conflicting_lanes_are_not_copied_and_referenced_pcurves_are_reported() {
    let shifted = wrapper(
        0x09,
        &scalars(&[2.0, 6.0, 1e-3, 10.0, 14.0, 2.0, 6.0, 1e-3]),
    );
    let none = BTreeMap::new();
    let conflicting_wrapper = [(WRAPPER, 3.0, 1), (WRAPPER, 4.0, 1)];
    assert_eq!(
        completed(&shifted, &conflicting_wrapper, &none),
        conflicting_wrapper
    );
    let conflicting_first = [(FIRST, 3.0, 1), (FIRST, 4.0, 1), (WRAPPER, 3.0, 1)];
    assert_eq!(
        completed(&shifted, &conflicting_first, &none),
        conflicting_first
    );
    let edges = BTreeMap::from([(
        40,
        B5Edge {
            object_id: 40,
            support: WRAPPER,
            vertices: [1, 2],
            parameter_incidences: [50, 50],
            terminal_control: B5EdgeTerminalControl::Control21,
        },
    )]);
    let by_id = HashMap::from([(WRAPPER, &shifted)]);
    let mut ids = super::referenced_pcurves(&edges, &by_id)
        .into_iter()
        .collect::<Vec<_>>();
    ids.sort_unstable();
    assert_eq!(ids, [FIRST, SECOND]);
}
