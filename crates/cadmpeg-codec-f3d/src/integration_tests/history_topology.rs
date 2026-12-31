// SPDX-License-Identifier: Apache-2.0
//! A history that gives its states no topology says so.

use cadmpeg_ir::report::loss::LossNote;

use crate::loss::F3dLossCode;
use crate::test_support::history_stream::{one_edge_update_smbh, unheld_edge_revision_smbh};
use crate::test_support::round_trip::decode_smbh;

fn unread_topologies(smbh: &[u8]) -> Vec<LossNote> {
    let decoded = decode_smbh(smbh, "a design with one history");
    assert!(decoded.report().geometry_transferred());
    decoded
        .report()
        .losses
        .iter()
        .filter(|loss| loss.code == F3dLossCode::HistoryTopologyUnread.kind())
        .cloned()
        .collect()
}

#[test]
fn a_history_that_names_a_revision_it_does_not_hold_reports_its_missing_topology() {
    assert_eq!(unread_topologies(&unheld_edge_revision_smbh()).len(), 1);
    assert!(unread_topologies(&one_edge_update_smbh(|_| {})).is_empty());
}
