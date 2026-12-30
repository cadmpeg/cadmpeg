// SPDX-License-Identifier: Apache-2.0

use std::collections::BTreeMap;
use std::f64::consts::FRAC_PI_2;
use std::num::NonZeroU32;

use cadmpeg_ir::geometry::{CurveGeometry, SolvedCurveGeometry};

use crate::curve::{PcurveEndpoints, TwoChartPcurveSamples};
use crate::test_support::ruled_rows::{surface_row, Rail};

fn scan(path: [[f64; 2]; 2]) -> crate::container::ContainerScan<'static> {
    let mut scan = crate::test_support::empty_container_scan();
    let row = surface_row(5, false, &[Rail::lower_line(1), Rail::upper_arc()]);
    scan.surfaces.parameters =
        crate::decode::with_service_context(|ctx| crate::surface::parameter_records(ctx, &row))
            .expect("surface parameters");
    scan.curves.pcurves.push(PcurveEndpoints {
        curve_id: 10,
        faces: [NonZeroU32::new(5), None],
        face_0_endpoints: path,
        face_1_endpoints: [[0.0; 2]; 2],
        offset: 7,
    });
    scan
}

fn collect(
    scan: &crate::container::ContainerScan,
    vertices: [[f64; 3]; 2],
) -> BTreeMap<(u32, u32), super::RuledBoundary> {
    let [start, end] = vertices;
    super::collect(
        scan,
        &BTreeMap::from([(10, [1, 2])]),
        &BTreeMap::from([(1, start), (2, end)]),
    )
}

#[test]
fn rails_and_rulings_follow_the_edge_vertices_in_either_direction() {
    for (path, vertices, circular, length) in [
        (
            [[0.0, 0.0], [1.0, 0.0]],
            [[4.0, 0.0, 0.0], [0.0, 4.0, 0.0]],
            false,
            32.0_f64.sqrt(),
        ),
        (
            [[0.0, 1.0], [1.0, 1.0]],
            [[2.0, 0.0, 6.0], [0.0, 2.0, 6.0]],
            true,
            FRAC_PI_2,
        ),
        (
            [[1.0, 0.0], [1.0, 1.0]],
            [[0.0, 4.0, 0.0], [0.0, 2.0, 6.0]],
            false,
            40.0_f64.sqrt(),
        ),
    ] {
        for reversed in [false, true] {
            let scan = scan(path);
            let vertices = if reversed {
                [vertices[1], vertices[0]]
            } else {
                vertices
            };
            let edges = collect(&scan, vertices);
            let edge = edges.get(&(10, 5)).expect("proved boundary");
            assert!((edge.range[1] - length).abs() <= 1.0e-12);
            assert_eq!(
                matches!(edge.geometry.solved(), Some(SolvedCurveGeometry::Circle(_))),
                circular
            );
            let expected = path.map(|[u, v]| [u * FRAC_PI_2, v]);
            assert_eq!(
                edge.path,
                if reversed {
                    [expected[1], expected[0]]
                } else {
                    expected
                }
            );
            if let CurveGeometry::Solved(SolvedCurveGeometry::Circle(circle)) = &edge.geometry {
                assert!((circle.radius().get() - 2.0).abs() <= 1.0e-12);
                let direction = if reversed { -1.0 } else { 1.0 };
                assert!((circle.frame().axis().as_raw().z - direction).abs() <= 1.0e-12);
            }
        }
    }
}

#[test]
fn paths_that_contradict_vertices_or_leave_a_rail_or_ruling_state_no_boundary() {
    let vertices = [[4.0, 0.0, 0.0], [0.0, 4.0, 0.0]];
    for path in [
        [[0.0, 1.0], [1.0, 1.0]],
        [[0.0, 0.0], [1.0, 1.0]],
        [[0.0, 0.5], [1.0, 0.5]],
        [[0.0, 0.0], [1.1, 0.0]],
        [[0.0, 0.0], [f64::NAN, 0.0]],
    ] {
        assert!(collect(&scan(path), vertices).is_empty());
    }
    assert!(collect(
        &scan([[0.0, 0.0], [1.0, 0.0]]),
        [[4.0, 0.0, 0.0], [0.0, 4.1, 0.0]]
    )
    .is_empty());
}

#[test]
fn duplicate_endpoint_and_sample_readings_must_agree() {
    let vertices = [[4.0, 0.0, 0.0], [0.0, 4.0, 0.0]];
    for interior in [0.5, 1.5, f64::NAN] {
        let mut scan = scan([[0.0, 0.0], [1.0, 0.0]]);
        scan.curves.two_chart_pcurves.push(TwoChartPcurveSamples {
            curve_id: 10,
            faces: [5, 6],
            samples: vec![[[0.0, 0.0]; 2], [[interior, 0.0]; 2], [[1.0, 0.0]; 2]],
            offset: 9,
        });
        assert_eq!(
            collect(&scan, vertices).contains_key(&(10, 5)),
            interior == 0.5
        );
    }
    let mut scan = scan([[0.0, 0.0], [1.0, 0.0]]);
    let valid = scan.curves.pcurves.first().expect("path").clone();
    let mut conflicting = valid.clone();
    conflicting.face_0_endpoints = [[0.0, 1.0], [1.0, 1.0]];
    scan.curves.pcurves.push(conflicting);
    scan.curves.pcurves.push(valid);
    assert!(collect(&scan, vertices).is_empty());
    scan.curves.pcurves.reverse();
    assert!(collect(&scan, vertices).is_empty());
}

#[test]
fn a_sampled_path_that_retraces_a_rail_stays_unread() {
    let mut scan = scan([[0.0, 0.0], [1.0, 0.0]]);
    scan.curves.two_chart_pcurves.push(TwoChartPcurveSamples {
        curve_id: 10,
        faces: [5, 6],
        samples: [0.0, 0.75, 0.25, 1.0].map(|u| [[u, 0.0]; 2]).to_vec(),
        offset: 9,
    });
    assert!(collect(&scan, [[4.0, 0.0, 0.0], [0.0, 4.0, 0.0]]).is_empty());
}
