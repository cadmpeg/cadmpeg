// SPDX-License-Identifier: Apache-2.0
//! The welds, routes, motions, contact sets, and rules of a scope on the wire.

use cadmpeg_core::serde_erase::json;

use crate::document::Design;
use crate::test_support::round_trip::read_desktop;
use crate::test_support::scope_records::scope_records;

/// §2.5: each record is written as it is read.
#[test]
fn each_scope_record_is_written_as_it_is_read() {
    let design = scope_records("part", "hinge", "width", "path");
    let read: Design = read_desktop(&json::to_string(&design).unwrap()).unwrap();
    assert_eq!(read, design);
}
