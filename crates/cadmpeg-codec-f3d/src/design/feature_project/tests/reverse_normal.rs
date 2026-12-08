// SPDX-License-Identifier: Apache-2.0

use crate::test_support::reverse_normal::linked;

const STREAM: &str = "f3d:native/BulkStream.dat";

#[test]
fn placed_linked_scopes_without_a_timeline_item_for_their_link_are_not_record_ordered() {
    const LINK: &str = "180f14e0-154e-434b-acff-8bfbd101803c";
    let scopes = [linked(100, Some(LINK)), linked(200, Some(LINK))];
    let ordinals: std::collections::HashMap<(&str, u32), u64> = scopes
        .iter()
        .zip(0..)
        .map(|(scope, ordinal)| ((STREAM, scope.record_index), ordinal))
        .collect();
    assert!(
        crate::design::feature_project::reverse_normal::record_ordered_linked_scopes(
            &scopes,
            &[],
            &ordinals
        )
        .is_empty()
    );
}
