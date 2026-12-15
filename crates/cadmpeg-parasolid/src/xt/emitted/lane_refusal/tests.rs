// SPDX-License-Identifier: Apache-2.0
//! Unit test of the shared lane-refusal sink.

use super::LaneRefusals;
use cadmpeg_ir::geometry::nurbs::NurbsError;

#[test]
fn lane_refusal_records_named_message() {
    let mut refusals = LaneRefusals::new();
    refusals.note("record", &NurbsError::Structure("invalid".into()));
    assert_eq!(refusals.take_records(), ["record: invalid"]);
}
