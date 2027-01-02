// SPDX-License-Identifier: Apache-2.0

use super::read;
use crate::design_read::nodes::{Profile, Role};
use crate::resolved_features::datums::Datums;
use crate::test_support::history::{classed_feature, history};

#[test]
fn a_profile_that_no_record_holds_keeps_its_source() {
    let absent = || Profile::Record("77".into());
    for (class, role) in [
        ("moExtrusion_c", Role::Extrude(absent())),
        ("moRevolution_c", Role::Revolve(absent())),
        (
            "moSweep_c",
            Role::Sweep {
                profile: absent(),
                path: false,
            },
        ),
    ] {
        let mut feature = classed_feature("feature", 9, Some(class));
        let profile = cadmpeg_core::nonblank_literal!("Profile");
        feature.properties.insert(profile, "77".into());
        let nodes = read(
            &[history(vec![feature])],
            &Datums::default(),
            &[],
            &crate::resolved_features::stream_votes::StreamVotes::default(),
        )
        .unwrap();
        assert_eq!(nodes[0].role, role, "{class}");
    }
}
