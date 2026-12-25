// SPDX-License-Identifier: Apache-2.0
//! Operation offsets and extent-slot spans of reference-aware Extrude scopes.

use super::super::parameter_scopes::direct_extrude_operation_valid;

#[test]
fn operation_offset_overflow_is_refused() {
    assert!(!direct_extrude_operation_valid(u64::MAX, false, 27));
    assert!(!direct_extrude_operation_valid(u64::MAX, true, 21));
}
