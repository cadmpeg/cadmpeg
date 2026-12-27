// SPDX-License-Identifier: Apache-2.0
//! End-to-end contract for the spans of the extrudes of a part.

use cadmpeg_ir::design::feature::FeatureOperation;

use crate::test_support::decode_prt;

const CTC_03: &[u8] =
    include_bytes!("../../../../corpus/nist-pmi/nx/nist_ctc_03_asme1_nx1980_rc.prt");

#[test]
fn each_extrude_of_ctc_03_states_its_span() {
    let result = decode_prt(CTC_03.to_vec());
    let spans = result
        .ir()
        .design
        .features
        .iter()
        .filter_map(|feature| match &feature.definition.operation {
            FeatureOperation::Extrude(extrude) => Some(extrude.span.is_some()),
            _ => None,
        })
        .collect::<Vec<_>>();
    assert_eq!(spans, [true; 9]);
}
