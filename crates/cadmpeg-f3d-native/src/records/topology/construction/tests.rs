// SPDX-License-Identifier: Apache-2.0
//! Construction operand groups, frames, paths and identities on the wire.

use cadmpeg_test_support::refusal::{refusal, states_the_key};

#[test]
fn a_top_level_topology_key_names_itself_in_its_refusal() {
    for key in ["transform", "transform_offset", "compact_variant"] {
        states_the_key(
            key,
            &refusal::<super::DesignConstructionOperandPathWire>(key),
        );
    }
    for key in ["first_related_identity", "second_related_identity"] {
        states_the_key(
            key,
            &refusal::<super::DesignConstructionTrackingPathWire>(key),
        );
    }
}
