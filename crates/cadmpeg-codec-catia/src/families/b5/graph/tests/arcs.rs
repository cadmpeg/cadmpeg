// SPDX-License-Identifier: Apache-2.0

use super::super::{
    evaluate_pcurve, pcurve_nurbs_knots, rolling_ball_width, settle_occurrence_senses, B5Edge,
    B5IncidenceLane, B5Loop, B5ParameterIncidence, B5Pcurve, B5PcurveContext,
    B5PcurveParameterization, B5Record, B5SupportedSurface, B5SupportedSurfaceParameters,
    B5Surface,
};
use crate::families::b5::graph::controls::B5EdgeTerminalControl;
use crate::families::b5::tests::{test_loop_members, test_loop_metadata};
use crate::test_support::test_a5a8::a8_freeform_curve_stream;
use crate::test_support::test_b5;
use std::collections::BTreeMap;

/// A loop whose members run over `edges` with one stored control triple each.
fn sensed_loop(controls: &[[i16; 3]]) -> B5Loop {
    let count = u32::try_from(controls.len()).expect("small loop");
    let pcurves = (0..count).map(|member| 100 + member).collect::<Vec<_>>();
    let edges = (0..count).map(|member| 200 + member).collect::<Vec<_>>();
    let mut members = test_loop_members(&pcurves, &edges);
    for (member, controls) in members.iter_mut().zip(controls) {
        member.controls = *controls;
    }
    B5Loop {
        object_id: 1,
        members,
        metadata: test_loop_metadata(),
        surface: 2,
    }
}

fn edges(vertices: &[[u32; 2]]) -> BTreeMap<u32, B5Edge> {
    (200..)
        .zip(vertices)
        .map(|(object_id, vertices)| {
            (
                object_id,
                B5Edge {
                    object_id,
                    support: 300,
                    vertices: *vertices,
                    parameter_incidences: [0, 0],
                    terminal_control: B5EdgeTerminalControl::Control21,
                },
            )
        })
        .collect()
}

fn first_controls(loop_: &B5Loop) -> Vec<i16> {
    loop_
        .members
        .iter()
        .map(|member| member.controls[0])
        .collect()
}

#[test]
fn a_loop_that_closes_against_its_edge_senses_reverses_every_edge() {
    let mut against = sensed_loop(&[[1, 1, 1], [-1, 1, 1], [1, -1, 1]]);
    settle_occurrence_senses(
        &mut against,
        &edges(&[[11, 10], [11, 12], [10, 12]]),
        &BTreeMap::new(),
        &BTreeMap::new(),
        &BTreeMap::new(),
    );
    assert_eq!(first_controls(&against), [-1, 1, -1]);
    assert_eq!(
        against
            .members
            .iter()
            .map(|member| member.controls[2])
            .collect::<Vec<_>>(),
        [1, 1, 1]
    );

    let mut along = sensed_loop(&[[1, 1, 1], [-1, 1, 1], [1, -1, 1]]);
    settle_occurrence_senses(
        &mut along,
        &edges(&[[10, 11], [12, 11], [12, 10]]),
        &BTreeMap::new(),
        &BTreeMap::new(),
        &BTreeMap::new(),
    );
    assert_eq!(first_controls(&along), [1, -1, 1]);

    let mut open = sensed_loop(&[[1, 1, 1], [1, 1, 1], [1, 1, 1]]);
    settle_occurrence_senses(
        &mut open,
        &edges(&[[10, 11], [11, 12], [13, 14]]),
        &BTreeMap::new(),
        &BTreeMap::new(),
        &BTreeMap::new(),
    );
    assert_eq!(first_controls(&open), [1, 1, 1]);
}

#[test]
fn a_loop_that_closes_both_ways_follows_its_pcurve_senses() {
    let edges = edges(&[[10, 11], [11, 10]]);
    let incidence = |object_id, parameter: f64| {
        let lanes = [100, 101]
            .map(|curve| B5IncidenceLane {
                curve,
                parameter: test_b5::finite(parameter),
                control: 1,
            })
            .to_vec();
        (object_id, B5ParameterIncidence { object_id, lanes })
    };
    let incidences = BTreeMap::from([incidence(20, 0.5), incidence(21, 2.0)]);
    let edge_incidences = BTreeMap::from([(200, [20, 21]), (201, [20, 21])]);
    for (controls, expected) in [
        ([[1, 1, 1], [1, 1, 1]], [1, 1]),
        ([[1, 1, -1], [1, 1, -1]], [-1, -1]),
        ([[-1, 1, 1], [-1, 1, 1]], [1, 1]),
        ([[1, 1, 1], [1, 1, -1]], [1, 1]),
    ] {
        let mut loop_ = sensed_loop(&controls);
        settle_occurrence_senses(
            &mut loop_,
            &edges,
            &BTreeMap::new(),
            &edge_incidences,
            &incidences,
        );
        assert_eq!(first_controls(&loop_), expected, "{controls:?}");
    }
}

fn class21_pcurve(payload: Vec<u8>) -> Option<B5Pcurve> {
    super::super::spline_pcurve::parse(&B5Record {
        offset: 0,
        family: 0xb5,
        class: 0x21,
        object_id: 7,
        payload,
    })
}

/// A degree-3 class-21 payload over four knots with one double interior knot.
fn cubic_payload(origin: u8, arcs: [u8; 2], limits: [f64; 2], terminal: &[u8]) -> Vec<u8> {
    let mut payload = vec![0x81, 0x83, 0x01, 0x0d, 0x01, 0x01, 0x11, origin];
    for knot in [-1.0f64, 0.0, 2.0, 5.0] {
        payload.extend_from_slice(&knot.to_le_bytes());
    }
    payload.extend_from_slice(&[0x11, 0x05, 0x09, 0x11]);
    // The Greville abscissae make the first coordinate equal the parameter.
    let knots = [-1.0f64, -1.0, -1.0, -1.0, 0.0, 2.0, 2.0, 5.0, 5.0, 5.0, 5.0];
    for pole in 0..7 {
        let abscissa = (knots[pole + 1] + knots[pole + 2] + knots[pole + 3]) / 3.0;
        payload.extend_from_slice(&abscissa.to_le_bytes());
        payload.extend_from_slice(&4.0f64.to_le_bytes());
    }
    payload.extend_from_slice(&arcs);
    for value in [limits[0], limits[1], 1.0, 0.0] {
        payload.extend_from_slice(&value.to_le_bytes());
    }
    payload.extend_from_slice(terminal);
    payload
}

#[test]
fn class21_limits_count_arcs_from_the_origin_knot() {
    let terminals: [&[u8]; 5] = [
        &[0x00, 0x07],
        &[0x01, 0x11, 0x00, 0x07],
        &[0x01, 0x19, 0x00, 0x07],
        &[0x01, 0x09, 0x01, 0x11, 0x07],
        &[0x01, 0x11, 0x01, 0x11, 0x07],
    ];
    for terminal in terminals {
        let payload = cubic_payload(0x05, [0x05, 0x09], [0.5, 2.5], terminal);
        let pcurve = class21_pcurve(payload).expect("cubic class-21 pcurve");
        assert_eq!(pcurve.degree, 3);
        assert_eq!(pcurve.multiplicities, [4, 1, 2, 4]);
        assert_eq!(
            pcurve.parameterization,
            B5PcurveParameterization::Arcs { origin: 1 }
        );
        assert_eq!(
            pcurve.parameter_range,
            Some(test_b5::finite_pair([0.5, 4.5]))
        );
        assert_eq!(
            pcurve_nurbs_knots(&pcurve).expect("clamped knots").len(),
            11
        );
        for parameter in [0.5, 1.75, 4.5] {
            let [u, v] = crate::test_support::with_service_context(|ctx| {
                evaluate_pcurve(ctx, &pcurve, parameter)
            })
            .expect("within the service limits")
            .expect("parameter inside the pcurve");
            assert!((u - parameter).abs() < 1e-12 && (v - 4.0).abs() < 1e-12);
        }
    }
    let before_the_first_knot = cubic_payload(0x01, [0x05, 0x09], [-0.5, 0.5], &[0x00, 0x07]);
    assert!(class21_pcurve(before_the_first_knot).is_none());
    let past_the_last_knot = cubic_payload(0x05, [0x05, 0x0d], [0.5, 2.5], &[0x00, 0x07]);
    assert!(class21_pcurve(past_the_last_knot).is_none());
}

#[test]
fn an_incidence_parameter_is_local_to_its_arc() {
    let payload = cubic_payload(0x05, [0x05, 0x09], [0.0, 3.0], &[0x00, 0x07]);
    let pcurves = BTreeMap::from([(7, class21_pcurve(payload).expect("cubic class-21 pcurve"))]);
    let surfaces = BTreeMap::from([(
        3,
        B5Surface::Plane {
            origin: test_b5::point([0.0; 3]),
            frame: test_b5::plane_frame([1.0, 0.0, 0.0], [0.0, 1.0, 0.0]),
            direction_v: test_b5::exact_unit([0.0, 1.0, 0.0]),
            u_range: test_b5::increasing([-10.0, 10.0]),
            v_range: test_b5::increasing([-10.0, 10.0]),
        },
    )]);
    let geometry = B5PcurveContext {
        pcurves: &pcurves,
        opaque_pcurves: &BTreeMap::new(),
        surfaces: &surfaces,
        profiles: &BTreeMap::new(),
        extrusions: &BTreeMap::new(),
        rolling_ball_widths: &BTreeMap::new(),
        edge_parameter_incidences: &BTreeMap::new(),
        parameter_incidences: &BTreeMap::new(),
    };
    for (control, local, expected) in [(1, 0.5, 0.5), (2, 0.5, 2.5), (2, 3.0, 5.0), (32, 0.5, 0.5)]
    {
        let lane = B5IncidenceLane {
            curve: 7,
            parameter: test_b5::finite(local),
            control,
        };
        let point = crate::test_support::with_service_context(|ctx| {
            super::super::lift_parameter_incidence(ctx, &lane, &geometry)
        })
        .expect("within the service limits")
        .expect("lifted incidence");
        assert!(point.distance(cadmpeg_ir::math::Point3::new(expected, 4.0, 0.0)) < 1e-12);
    }
}

#[test]
fn a_rolling_ball_pcurve_runs_to_the_construction_radius_across_the_section() {
    let mut stream = a8_freeform_curve_stream();
    // The second station repeats the section of the first at a unit height.
    let (first, second) = stream[36..196].split_at_mut(80);
    second.copy_from_slice(first);
    for height in [2, 5, 8] {
        second[8 * height..8 * height + 8].copy_from_slice(&1.0f64.to_le_bytes());
    }
    let jet = crate::families::a5a8::records::a8_freeform_curves(
        &stream,
        crate::families::object_frames::object_stream_frames(&stream),
    )
    .pop()
    .expect("rolling-ball jet");
    let definition = crate::families::a5a8::records::rolling_ball_jet_definition(&jet)
        .expect("rolling-ball definition");
    let surfaces = BTreeMap::from([(
        3,
        B5Surface::RollingBall {
            carrier_object_id: 5,
            definition: Box::new(definition.clone()),
        },
    )]);
    let supported = BTreeMap::from([(
        3,
        B5SupportedSurface {
            object_id: 3,
            carrier_surface: 5,
            support_surfaces: [0; 2],
            support_pcurves: [0; 2],
            parameters: B5SupportedSurfaceParameters::Radius {
                controls: [0x0d, 0x05, 0x03, 0x05, 0x01, 0x05],
                construction_radius: test_b5::positive_length(4.0),
            },
        },
    )]);
    let width = rolling_ball_width(&surfaces, &supported, 3, Some(3)).expect("section width");
    assert_eq!(width.get(), 4.0);
    let geometry = B5PcurveContext {
        pcurves: &BTreeMap::new(),
        opaque_pcurves: &BTreeMap::new(),
        surfaces: &surfaces,
        profiles: &BTreeMap::new(),
        extrusions: &BTreeMap::new(),
        rolling_ball_widths: &BTreeMap::from([(3, width)]),
        edge_parameter_incidences: &BTreeMap::new(),
        parameter_incidences: &BTreeMap::new(),
    };
    let station = 0.0;
    let lifted = crate::test_support::with_service_context(|ctx| {
        super::super::lift_surface_points(ctx, 3, [[station, 0.0], [station, 4.0]], &geometry)
    })
    .expect("within the service limits")
    .expect("section limits");
    for (point, section) in lifted.iter().zip([0.0, 1.0]) {
        let expected = cadmpeg_ir::eval::rolling_ball_jet_point(&definition, station, section)
            .expect("section limit");
        assert!(point.distance(expected.get()) < 1e-12);
    }
    assert!(lifted[0].distance(lifted[1].get()) > 0.1);
}
