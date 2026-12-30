// SPDX-License-Identifier: Apache-2.0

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

#[test]
fn a_membership_names_its_group_and_entity_at_its_creation() {
    let history = read(&current(), &stream(&LATER, &EARLIER, &[])).unwrap();
    assert_eq!(history.member_since(10, 20), history.created(10));
    assert_eq!(history.member_since(11, 20), history.created(11));
    assert_eq!(history.member_since(11, 21), history.created(11));
    assert_eq!(history.member_since(10, 21), None);
    assert_eq!(history.member_since(20, 10), None);
}

/// The group 11 takes the face 20 at the later change through a node that held
/// the membership in the group 10 before it.
#[test]
fn a_rewritten_node_states_its_new_membership_since_the_rewrite() {
    let older = [TestNode::member(31, 10, 20)];
    let later = [(11, GROUP), (21, FACE), (32, MEMBER_OF_GROUP)];
    let earlier = [(10, GROUP), (20, FACE), (31, MEMBER_OF_GROUP)];
    let mut partition = current().to_vec();
    partition.remove(4);
    let history = read(&partition, &stream(&later, &earlier, &older)).unwrap();
    assert_eq!(history.member_since(11, 20), history.created(11));
    assert_eq!(history.member_since(10, 20), None);
}

/// The later change replaces the node of the group 10 and the face 20 with
/// another node of the same pair.
#[test]
fn a_membership_holds_since_the_first_of_its_successive_nodes() {
    let mut partition = current().to_vec();
    partition[4] = TestNode::member(40, 10, 20);
    let deltas = DeltasStream::embedded(D)
        .delta(
            &[TestNode::member(30, 10, 20)],
            &[
                (11, GROUP),
                (21, FACE),
                (31, MEMBER_OF_GROUP),
                (32, MEMBER_OF_GROUP),
                (40, MEMBER_OF_GROUP),
            ],
            &[],
        )
        .marks(&[C])
        .delta(&[], &[], &[])
        .marks(&[B])
        .delta(&[], &EARLIER, &[])
        .marks(&[A])
        .terminator()
        .finish();
    let history = read(&partition, &deltas).unwrap();
    assert_eq!(history.member_since(10, 20), history.created(10));
    assert_eq!(history.created(40), history.created(11));
}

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

#[test]
fn an_initial_state_with_topology_states_no_history() {
    let without_face = [(10, GROUP), (30, MEMBER_OF_GROUP)];
    assert_eq!(
        read(&current(), &stream(&LATER, &without_face, &[])).unwrap_err(),
        HistoryError::InitialTopology { count: 1 }
    );
}

#[test]
fn a_face_surface_has_its_own_creation() {
    let partition = [TestNode::face(20, 21), TestNode::bare(PLANE, 21)];
    let history = read(&partition, &stream(&[(20, FACE)], &[(21, PLANE)], &[])).unwrap();
    let surface = history.surface_created(20).unwrap();
    assert_eq!(history.created(21), Some(surface));
    assert!(surface < history.created(20).unwrap());
    assert_eq!(history.surface_created(21), None);
}

#[test]
fn held_membership_counts_report_overflow_and_underflow() {
    let pair = (10_u32, 20_u32);
    let mut full = super::Held(std::collections::BTreeMap::from([(pair, usize::MAX)]));
    assert_eq!(full.step(&[], &[pair]), Err(HistoryError::CountOverflow));

    let mut zero = super::Held(std::collections::BTreeMap::from([(pair, 0)]));
    assert_eq!(zero.step(&[pair], &[]), Err(HistoryError::CountOverflow));
}
