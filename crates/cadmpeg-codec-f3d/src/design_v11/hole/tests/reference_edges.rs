// SPDX-License-Identifier: Apache-2.0
//! The position of a Hole that two reference distances place.

use super::*;

/// f3d.md: the distances to two reference edges give the position. The carrier
/// point lies at (10, 20, 30).
#[test]
fn two_reference_distances_decide_over_the_carrier_point() {
    let placed = |distances: [f64; 2]| {
        let edge = |record: u32| group(record, record, &[record + 1], DesignOperandRole::ROLE_0X21);
        let mut document = document(extent())
            .groups([edge(50), edge(60)])
            .parameter("RefDim1", LENGTH, number(distances[0]))
            .parameter("RefDim2", LENGTH, number(distances[1]));
        document.records.design_parameter_scopes[0]
            .try_edit(|draft| {
                draft.previous_history_state_id = Some(4);
                draft.layout_fixture_tail();
            })
            .unwrap();
        document.records.design_entity_selection_operands =
            vec![entity(51, 900, Some(7)), entity(61, 901, Some(8))];
        let straight = |slot: i64, ends: [[f64; 2]; 2]| {
            let point = |[x, y]: [f64; 2]| FinitePoint3::new(Point3::new(x, y, 30.0)).unwrap();
            let middle = [0, 1].map(|axis| 0.5 * (ends[0][axis] + ends[1][axis]));
            let mut side = edge_at(slot, point(middle));
            side.witness.endpoints = Some(ends.map(point));
            side
        };
        document.records.design_parameter_scopes[0].input_states = vec![state(
            4,
            vec![
                straight(7, [[4.0, 0.0], [4.0, 50.0]]),
                straight(8, [[0.0, 0.0], [40.0, 0.0]]),
            ],
        )];
        let stated = document.stated();
        let HolePositions::Placed(points) = &hole(&stated).positions else {
            panic!("expected a placed point")
        };
        assert_eq!(points[0].inputs.len(), 2);
        (
            points[0].resolved,
            stated.noted(F3dLossCode::HolePositionFromDistancesAssumed),
        )
    };
    let at = |x: f64, y: f64| FinitePoint3::new(Point3::new(x, y, 30.0));
    assert_eq!(placed([6.0, 20.0]), (at(10.0, 20.0), false));
    assert_eq!(placed([5.0, 22.0]), (at(9.0, 22.0), true));
}
