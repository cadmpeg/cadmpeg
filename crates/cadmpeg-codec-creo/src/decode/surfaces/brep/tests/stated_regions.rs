// SPDX-License-Identifier: Apache-2.0

use std::collections::BTreeMap;

use super::super::stated_regions::{separate_regions, StatedFace};
use super::{cylinder_boundaries, side_zero_loop, CylinderBoundaries};

const LOW: [[f64; 2]; 4] = [[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]];
const HIGH: [[f64; 2]; 4] = [[0.0, 3.0], [1.0, 3.0], [1.0, 4.0], [0.0, 4.0]];

struct Case {
    polygons: [[[f64; 2]; 4]; 2],
    accuracy: Option<f64>,
    /// Distance of one corner of the first loop from the ends of its paths.
    gap: f64,
    /// End of the last path of the first loop, on the same corner.
    last_end: Option<[f64; 2]>,
    /// The directions that every curve row states.
    directions: [u8; 2],
}

fn region_count(case: &Case) -> Option<usize> {
    let first = side_zero_loop(10..14);
    let second = side_zero_loop(20..24);
    let CylinderBoundaries {
        surface,
        bindings,
        mut solved_vertices,
        mut native_pcurves,
    } = cylinder_boundaries([&first, &second], case.polygons);
    solved_vertices.get_mut(&1).expect("first corner")[2] += case.gap;
    if let Some(end) = case.last_end {
        for (endpoints, _) in native_pcurves.get_mut(&(13, 5)).expect("last path") {
            endpoints[1] = end;
        }
    }
    let incidence = bindings
        .iter()
        .map(|binding| (binding.half_edge, binding))
        .collect::<BTreeMap<_, _>>();
    let mut scan = crate::test_support::empty_container_scan();
    scan.framing.model_accuracy = case
        .accuracy
        .and_then(cadmpeg_ir::scalar::PositiveReal::new);
    scan.curves.topology_rows = (10..14)
        .chain(20..24)
        .map(|id| crate::curve::CurveTopologyRow {
            id,
            type_byte: 0,
            feature_id: 0,
            directions: case.directions,
            faces: [std::num::NonZeroU32::new(5), None],
            next_edges: [0, 0],
            offset: 0,
        })
        .collect();
    crate::decode::with_service_context(|ctx| {
        separate_regions(
            ctx,
            &scan,
            &StatedFace {
                face_id: 5,
                surface: &surface,
                incidence: &incidence,
                solved_vertices: &solved_vertices,
                native_pcurves: &native_pcurves,
                chart_paths: &crate::curve::ChartPaths::new(&scan.curves.two_chart_pcurves),
            },
            &[&first, &second],
        )
    })
    .expect("separate the stated regions")
    .map(|regions| regions.len())
}

#[test]
fn stated_accuracy_splits_loops_whose_paths_end_beside_their_corners() {
    let case = |accuracy, gap| Case {
        polygons: [LOW, HIGH],
        accuracy,
        gap,
        last_end: None,
        directions: [0x01, 0xf6],
    };
    assert_eq!(region_count(&case(Some(0.1), 0.05)), Some(2));
    assert_eq!(region_count(&case(Some(0.1), 0.2)), None);
    assert_eq!(region_count(&case(None, 0.05)), None);
}

#[test]
fn loops_that_the_stated_accuracy_does_not_keep_apart_state_no_regions() {
    let raised = |height: f64| LOW.map(|[u, v]| [u, v + height]);
    let case = |height| Case {
        polygons: [LOW, raised(height)],
        accuracy: Some(0.1),
        gap: 0.0,
        last_end: None,
        directions: [0x01, 0xf6],
    };
    assert_eq!(region_count(&case(1.3)), Some(2));
    assert_eq!(region_count(&case(1.1)), None);
    assert_eq!(region_count(&case(0.5)), None);
}

#[test]
fn a_loop_that_goes_round_the_cylinder_states_no_region() {
    let round = [[0.0, 0.0], [2.0, 0.0], [4.0, 0.0], [5.0, 0.5]];
    let case = |last_end| Case {
        polygons: [round, HIGH],
        accuracy: Some(0.1),
        gap: 0.0,
        last_end,
        directions: [0x01, 0xf6],
    };
    assert_eq!(region_count(&case(None)), Some(2));
    assert_eq!(
        region_count(&case(Some([std::f64::consts::TAU, 0.0]))),
        None
    );
}

#[test]
fn an_edge_shorter_than_the_stated_accuracy_takes_its_stored_direction() {
    let nicked = [[0.0, 0.0], [1.0, 0.0], [1.0, 0.05], [0.0, 1.0]];
    let case = |directions| Case {
        polygons: [nicked, HIGH],
        accuracy: Some(0.1),
        gap: 0.0,
        last_end: None,
        directions,
    };
    assert_eq!(region_count(&case([0x01, 0xf6])), Some(2));
    assert_eq!(region_count(&case([0x00, 0x00])), None);
}
