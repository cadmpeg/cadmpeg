// SPDX-License-Identifier: Apache-2.0

use super::{check_fallback_faces, LaneFit, OperandLanes, Withdrawals};
use crate::history::topology_cache::TopologyQueryCache;
use crate::records::topology::face::DesignFaceOperand;
use crate::test_support::history::{bounded_face_operand, box_topology, recipe_operand_reference};
/// One recipe operand per lane, each naming its faces.
fn operand(lanes: &[&[i64]]) -> DesignFaceOperand {
    bounded_face_operand(
        lanes
            .iter()
            .zip(0..)
            .map(|(faces, ordinal)| recipe_operand_reference(ordinal, "1", 300, faces))
            .collect(),
    )
}
fn fit_of(operand: &DesignFaceOperand, faces: &[i64]) -> LaneFit {
    let topology = box_topology();
    let mut queries = TopologyQueryCache::default();
    OperandLanes::of(operand, &topology, &mut queries)
        .unwrap()
        .fit(faces, &topology, &mut queries)
}
fn fit(faces: &[i64], lanes: &[&[i64]]) -> LaneFit {
    fit_of(&operand(lanes), faces)
}
#[test]
fn a_face_set_fits_as_one_region() {
    // The back 30 touches the bottom 40 but not the front 20.
    assert_eq!(fit(&[20], &[&[30]]), LaneFit::Apart(0));
    assert_eq!(fit(&[20, 40], &[&[30]]), LaneFit::Touches);
}
#[test]
fn a_withdrawal_keeps_its_faces_by_operand() {
    let topology = box_topology();
    let mut queries = TopologyQueryCache::default();
    let mut operand = operand(&[&[40]]);
    operand.resolved_face_slots = vec![60];
    let mut withdrawals = Withdrawals::default();
    check_fallback_faces(&mut operand, &topology, &mut queries, &mut withdrawals);
    assert!(withdrawals.withdrew(&operand));
    // A later face must hold no withdrawn face and touch the lane of 40.
    assert!(!withdrawals.admits(&operand, &[60, 20], &topology, &mut queries));
    assert!(!withdrawals.admits(&operand, &[60], &topology, &mut queries));
    assert!(withdrawals.admits(&operand, &[20], &topology, &mut queries));
    assert!(!withdrawals.admits(&operand, &[10], &topology, &mut queries));
    let other = self::operand(&[&[40]]);
    let mut other = other;
    other.id = "another operand".into();
    assert!(withdrawals.admits(&other, &[60], &topology, &mut queries));
}
#[test]
fn a_group_member_needs_its_own_face_to_touch_its_lanes() {
    let topology = box_topology();
    let mut queries = TopologyQueryCache::default();
    // The back 30 touches the top 10 but not the front 20.
    let mut withdrawn = operand(&[&[30]]);
    withdrawn.resolved_face_slots = vec![60];
    let mut withdrawals = Withdrawals::default();
    check_fallback_faces(&mut withdrawn, &topology, &mut queries, &mut withdrawals);
    let mut other = operand(&[&[30]]);
    other.id = "another operand".into();
    // Only the other member's face touches the withdrawn member's lane.
    assert!(!withdrawals.admits_pairs(&[(&withdrawn, 20), (&other, 10)], &topology, &mut queries));
    assert!(withdrawals.admits_pairs(&[(&withdrawn, 10), (&other, 20)], &topology, &mut queries));
    // The group may not hand the withdrawn face to another member.
    assert!(!withdrawals.admits_pairs(&[(&withdrawn, 10), (&other, 60)], &topology, &mut queries));
}
