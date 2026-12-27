// SPDX-License-Identifier: Apache-2.0
//! Committed seeds must reach PSM history and match independently built records.

use std::path::PathBuf;

use crate::test_support::documents::{predecessor_streams, streams};

#[test]
fn generated_damaged_document_seeds_match_the_specification_builders() {
    let root =
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../cadmpeg-fuzz/seeds/solidedge_codec");
    for (name, previous, reverse) in [
        ("predecessor-chain", [0, 1], false),
        ("reverse-objects", [0, 1], true),
        ("self-reference", [1, 1], false),
        ("parent-cycle", [2, 1], false),
    ] {
        let bytes = std::fs::read(root.join(name)).expect("committed generated seed");
        let mut expected = predecessor_streams(previous, reverse);
        expected.sort();
        assert_eq!(streams(&bytes), expected, "{name}");
        let decoded = crate::test_support::decode(bytes);
        if previous == [0, 1] {
            let ids = decoded
                .ir()
                .design
                .features
                .iter()
                .map(|feature| feature.id.clone())
                .collect::<Vec<_>>();
            assert_eq!(
                ids,
                [
                    crate::feature_list::feature_id(1),
                    crate::feature_list::feature_id(2)
                ]
            );
        } else {
            assert!(decoded.report().losses.iter().any(|loss| loss.code
                == crate::loss::SolidEdgeLossCode::FeatureNavigatorAbsent
                    .note("")
                    .code));
        }
    }
}
