// SPDX-License-Identifier: Apache-2.0

use super::super::{MainLineError, ReplayError};
use super::{HistoryError, PartitionHistory};
use crate::records::node_type::{FACE, GROUP, MEMBER_OF_GROUP, PLANE};
use crate::records::{DeltasRecords, PrimaryRecords};
use crate::test_support::replay::{embedded_partition, DeltasStream, Mark, TestNode};

const D: Mark = Mark {
    xmt: 100,
    preceding: 101,
    identifier: 9,
};
const C: Mark = Mark {
    xmt: 101,
    preceding: 102,
    identifier: 7,
};
const B: Mark = Mark {
    xmt: 102,
    preceding: 103,
    identifier: 5,
};
const A: Mark = Mark {
    xmt: 103,
    preceding: 1,
    identifier: 3,
};

/// The partition at mark D. The change from A to B created face 20 with its
/// GROUP 10 and membership 30; the change from B to C is empty; the change
/// from C to D created face 21, GROUP 11, and a membership of each face.
fn current() -> [TestNode; 7] {
    [
        TestNode::bare(FACE, 20),
        TestNode::bare(FACE, 21),
        TestNode::group(10, 1),
        TestNode::group(11, 1),
        TestNode::member(30, 10, 20),
        TestNode::member(31, 11, 20),
        TestNode::member(32, 11, 21),
    ]
}

const LATER: [(u32, u16); 4] = [
    (11, GROUP),
    (21, FACE),
    (31, MEMBER_OF_GROUP),
    (32, MEMBER_OF_GROUP),
];

const EARLIER: [(u32, u16); 3] = [(10, GROUP), (20, FACE), (30, MEMBER_OF_GROUP)];

fn stream(later: &[(u32, u16)], earlier: &[(u32, u16)], older: &[TestNode]) -> Vec<u8> {
    DeltasStream::embedded(D)
        .delta(&[], later, older)
        .marks(&[C])
        .delta(&[], &[], &[])
        .marks(&[B])
        .delta(&[], earlier, &[])
        .marks(&[A])
        .terminator()
        .finish()
}

fn read(partition: &[TestNode], deltas: &[u8]) -> Result<PartitionHistory, HistoryError> {
    let bytes = embedded_partition(partition);
    let primary = PrimaryRecords::read(&bytes).unwrap().unwrap();
    let records = DeltasRecords::read(deltas).unwrap();
    PartitionHistory::read(&primary, &records)
}

/// Each partition node is created by the change whose map lists it (§4.2
/// "Main-line replay"), and creation marks compare in main-line order.
#[test]
fn a_node_is_created_by_the_change_whose_map_lists_it() {
    let history = read(&current(), &stream(&LATER, &EARLIER, &[])).unwrap();
    let group = history.created(10).unwrap();
    assert_eq!(history.created(20), Some(group));
    let later = history.created(11).unwrap();
    assert_eq!(history.created(21), Some(later));
    assert!(group < later);
    assert_eq!(history.created(99), None);
}

/// A membership holds since the mark that creates its node, for the GROUP
/// and the entity that the node names at that mark.
#[test]
fn a_membership_names_its_group_and_entity_at_its_creation() {
    let history = read(&current(), &stream(&LATER, &EARLIER, &[])).unwrap();
    assert_eq!(history.member_since(30, 10, 20), history.created(10));
    assert_eq!(history.member_since(31, 11, 20), history.created(11));
    assert_eq!(history.member_since(31, 10, 20), None);
    assert_eq!(history.member_since(31, 11, 21), None);
    assert_eq!(history.member_since(20, 11, 21), None);
}

/// A later change can give a membership node another GROUP. The node then
/// states no membership in the current GROUP since its creation.
#[test]
fn a_rewritten_membership_does_not_hold_since_its_creation() {
    let older = [TestNode::member(30, 10, 20)];
    let mut partition = current();
    partition[4] = TestNode::member(30, 11, 20);
    let history = read(&partition, &stream(&LATER, &EARLIER, &older)).unwrap();
    assert_eq!(history.member_since(30, 11, 20), None);
    assert_eq!(history.member_since(30, 10, 20), history.created(20));
}

/// The current mark, each mark that empty deltas join to it, and each mark
/// whose state holds no topology add no state to the partition.
#[test]
fn marks_of_the_partition_state_and_of_a_state_without_topology_are_redundant() {
    let history = read(&current(), &stream(&LATER, &EARLIER, &[])).unwrap();
    assert_eq!(
        history
            .redundant_marks()
            .iter()
            .copied()
            .collect::<Vec<_>>(),
        [D.xmt, A.xmt]
    );
    let joined = DeltasStream::embedded(D)
        .delta(&[], &[], &[])
        .marks(&[C])
        .delta(&[], &LATER, &[])
        .marks(&[B])
        .delta(&[], &EARLIER, &[])
        .marks(&[A])
        .terminator()
        .finish();
    let history = read(&current(), &joined).unwrap();
    assert_eq!(
        history
            .redundant_marks()
            .iter()
            .copied()
            .collect::<Vec<_>>(),
        [D.xmt, C.xmt, A.xmt]
    );
}

/// The state at the initial mark holds no topology.
#[test]
fn an_initial_state_with_topology_states_no_history() {
    let without_face = [(10, GROUP), (30, MEMBER_OF_GROUP)];
    assert_eq!(
        read(&current(), &stream(&LATER, &without_face, &[])).unwrap_err(),
        HistoryError::InitialTopology { count: 1 }
    );
}

#[test]
fn a_delta_that_does_not_apply_states_no_history() {
    let absent = [(10, GROUP), (20, FACE), (99, FACE), (30, MEMBER_OF_GROUP)];
    assert_eq!(
        read(&current(), &stream(&LATER, &absent, &[])).unwrap_err(),
        HistoryError::Replay(ReplayError::RemovedAbsent {
            mark: B.identifier,
            xmt: 99
        })
    );
}

#[test]
fn a_main_line_that_stops_before_the_initial_mark_states_no_history() {
    let stopped = DeltasStream::embedded(D).delta(&[], &LATER, &[]).finish();
    assert_eq!(
        read(&current(), &stopped).unwrap_err(),
        HistoryError::Line(MainLineError::MissingMark { xmt: C.xmt })
    );
}

/// A FACE and its surface are created by the changes whose maps list each.
#[test]
fn a_face_surface_has_its_own_creation() {
    let partition = [TestNode::face(20, 21), TestNode::bare(PLANE, 21)];
    let history = read(&partition, &stream(&[(20, FACE)], &[(21, PLANE)], &[])).unwrap();
    let surface = history.surface_created(20).unwrap();
    assert_eq!(history.created(21), Some(surface));
    assert!(surface < history.created(20).unwrap());
    assert_eq!(history.surface_created(21), None);
}
