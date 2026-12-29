// SPDX-License-Identifier: Apache-2.0
//! End-to-end contract for the bodies that an extrude joins or cuts.

use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::options::{Boolean, Targets};
use cadmpeg_ir::design::selection::{PickTarget, Picks};

use crate::test_support::{decode_prt, timeline_features};

const CTC_03: &[u8] =
    include_bytes!("../../../../corpus/nist-pmi/nx/nist_ctc_03_asme1_nx1980_rc.prt");

#[test]
fn ctc_03_extrudes_combine_with_the_last_result_of_their_body() {
    let result = decode_prt(CTC_03.to_vec());
    let features = timeline_features(&result.ir().design);
    let mut targets = Vec::new();
    for (place, feature) in features.iter().enumerate() {
        let FeatureOperation::Extrude(extrude) = &feature.definition.operation else {
            continue;
        };
        let Some(Boolean::Apply {
            targets: Some(Targets::Selected(selection)),
            ..
        }) = &extrude.output.boolean
        else {
            assert_eq!(extrude.output.boolean, Some(Boolean::NewBody));
            continue;
        };
        let Picks::Named(picks) = &selection.picks else {
            panic!("a named target of {}", feature.id);
        };
        let [pick] = picks.as_slice() else {
            panic!("one target of {}", feature.id);
        };
        let PickTarget::FeatureResult(target) = &pick.target else {
            panic!("the result of a feature: {:?}", pick.target);
        };
        let written = features[..place]
            .iter()
            .find(|earlier| earlier.id == *target)
            .expect("an earlier feature");
        targets.push(written.name.as_deref().expect("a labeled feature"));
    }
    let (extrude, hole) = ("EXTRUDE", "SIMPLE HOLE");
    assert_eq!(
        targets,
        [extrude, extrude, extrude, extrude, hole, hole, hole, "BLEND"]
    );
}
