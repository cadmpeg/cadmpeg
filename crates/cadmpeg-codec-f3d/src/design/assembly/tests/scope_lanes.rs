// SPDX-License-Identifier: Apache-2.0
//! The alignment owners that the length and the class pair of a scope state.

use crate::design::assembly::AssemblyScopeGeneration;
use cadmpeg_f3d_native::records::feature::scope::{DesignFeatureKind, DesignParameterScope};

#[test]
fn the_class_pair_and_the_length_state_the_alignment_owners() {
    let assemble = DesignFeatureKind::Assemble;
    for (kind, class, paired, frame_length, owner_count, lanes) in [
        (assemble.clone(), "406", "261", 671, 6, Some((4, 6))),
        (assemble.clone(), "283", "264", 671, 6, Some((4, 6))),
        (assemble.clone(), "347", "260", 744, 8, Some((4, 8))),
        (assemble.clone(), "283", "264", 748, 8, Some((4, 8))),
        (assemble.clone(), "283", "264", 748, 14, Some((8, 12))),
        (assemble.clone(), "301", "302", 748, 8, None),
        (assemble.clone(), "301", "302", 968, 28, Some((4, 8))),
        (assemble, "301", "302", 444, 7, None),
        (
            DesignFeatureKind::AsBuilt,
            "301",
            "302",
            444,
            7,
            Some((0, 4)),
        ),
    ] {
        let mut scope =
            DesignParameterScope::try_empty("f3d:Design/BulkStream.dat:scope#90", kind, 90)
                .unwrap();
        scope
            .try_edit(|draft| {
                draft.class_tag = class.to_owned().try_into().unwrap();
                draft.paired_class_tag = paired.to_owned().try_into().unwrap();
                draft.frame_length = frame_length;
                draft.layout_fixture_in_frame();
            })
            .unwrap();
        assert_eq!(
            AssemblyScopeGeneration::for_scope(&scope).alignment_lane_bounds(owner_count),
            lanes,
            "{class}/{paired} {frame_length}"
        );
    }
}
