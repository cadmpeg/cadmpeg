// SPDX-License-Identifier: Apache-2.0
//! End-to-end contract for the construction order of the features of a part.

use cadmpeg_ir::design::container::Container;
use cadmpeg_ir::design::refs::Member;

use crate::test_support::decode_prt;

const CTC_03: &[u8] =
    include_bytes!("../../../../corpus/nist-pmi/nx/nist_ctc_03_asme1_nx1980_rc.prt");

/// The labels of the features of a part, in the order of its timeline.
fn timeline(bytes: Vec<u8>) -> Vec<String> {
    let result = decode_prt(bytes);
    let design = &result.ir().design;
    let [Container::Ordered { members, .. }] = design.containers.as_slice() else {
        panic!("one timeline");
    };
    members
        .iter()
        .map(|member| {
            let Member::Feature(id) = member else {
                panic!("a timeline of features");
            };
            let feature = design.features.iter().find(|feature| feature.id == *id);
            feature
                .and_then(|feature| feature.name.clone())
                .expect("an operation label")
        })
        .collect()
}

fn first(labels: &[String], label: &str) -> Option<usize> {
    labels.iter().position(|other| other == label)
}

#[test]
fn ctc_03_features_follow_the_chain_of_its_operations() {
    let labels = timeline(CTC_03.to_vec());
    // Nine more operations are the instances of patterns.
    assert_eq!(labels.len(), 109);
    assert_eq!(
        labels[..7],
        [
            "DATUM_CSYS",
            "DATUM_CSYS",
            "SKETCH",
            "EXTRUDE",
            "DATUM_PLANE",
            "DATUM_CSYS",
            "SKETCH"
        ]
    );
    // The stand-in record of the part is no step of the construction.
    assert_eq!(first(&labels, "DELETE"), None);
    assert!(first(&labels, "EXTRUDE") < first(&labels, "HOLE PACKAGE"));
}

#[test]
fn a_delete_of_a_body_outside_the_chain_leaves_the_order_by_offset() {
    /// Zero bytes in the payload of the `DELETE`, which has the second lowest offset.
    const ZEROS: std::ops::Range<usize> = 656_911..656_916;
    let mut bytes = CTC_03.to_vec();
    assert_eq!(bytes[ZEROS], [0; 5]);
    // A primary-body field.
    bytes[ZEROS].copy_from_slice(&[0x01, 0x02, 0x10, 0x41, 0xff]);
    let labels = timeline(bytes);
    assert_eq!(labels.len(), 119);
    assert_eq!(first(&labels, "DELETE"), Some(117));
    assert!(first(&labels, "HOLE PACKAGE") < first(&labels, "EXTRUDE"));
}
