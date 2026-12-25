// SPDX-License-Identifier: Apache-2.0

use super::{agreed_range, AgreedRange};
use crate::test_support::test_neutral_topology::x_axis_line;
use crate::test_support::with_service_context;
use cadmpeg_ir::math::Point3;
use cadmpeg_ir::units::FiniteVector;

fn on_axis(ends: [f64; 2]) -> [Point3; 2] {
    ends.map(|x| Point3::new(x, 0.0, 0.0))
}

fn agreed(edges: &[([f64; 2], Option<[Point3; 2]>)]) -> AgreedRange<usize> {
    let edges = edges
        .iter()
        .enumerate()
        .map(|(edge, (range, points))| (FiniteVector::new(*range).expect("range"), *points, edge));
    with_service_context(&[], |ctx| agreed_range(ctx, &x_axis_line(), edges, 1.0e-3))
        .expect("the line evaluates")
}

#[test]
fn edges_with_one_range_are_one_answer() {
    let range = [0.0, 2.0];
    assert_eq!(
        agreed(&[(range, Some(on_axis(range))), (range, None)]),
        AgreedRange::Stated(FiniteVector::new(range).expect("range"), 0)
    );
    assert_eq!(
        agreed(&[(range, None), ([1.0, 2.0], None)]),
        AgreedRange::Different
    );
}

#[test]
fn an_edge_that_misses_its_points_states_no_range() {
    let missed = ([5.0, 6.0], Some(on_axis([10.0, 11.0])));
    let met = ([0.0, 2.0], Some(on_axis([0.0, 2.0])));
    assert_eq!(agreed(&[missed]), AgreedRange::Unstated);
    assert_eq!(
        agreed(&[missed, met]),
        AgreedRange::Stated(FiniteVector::new(met.0).expect("range"), 1)
    );
}
