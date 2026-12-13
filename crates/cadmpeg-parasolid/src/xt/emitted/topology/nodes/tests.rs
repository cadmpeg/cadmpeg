// SPDX-License-Identifier: Apache-2.0

use super::sequence;
use crate::test_support::parasolid::sequence::topology_sequence;

#[test]
fn a_stopped_sequence_has_no_node_tables() {
    let (mut payload, _) = topology_sequence();
    payload.truncate(payload.len() - 4);
    assert!(sequence(&payload).is_none());
}

// ---- Committed writer-output fixtures: typed ownership read two ways ----
