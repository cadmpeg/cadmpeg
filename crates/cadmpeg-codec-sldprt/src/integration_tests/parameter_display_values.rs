// SPDX-License-Identifier: Apache-2.0
//! Bare dimension displays whose feature holds a scalar of the dimension's
//! class under the dimension's name take that scalar's stored value.

use super::decode;

/// In each part a dimension's decoder parameter gives the dimension a length
/// kind and no stored value, and its feature holds a length scalar under the
/// dimension's name that the display shows: the dimension takes that
/// scalar's value, so no parameter holds the display's rounded number.
#[test]
fn a_displayed_length_takes_the_length_scalar_under_its_name() {
    let root = concat!(env!("CARGO_MANIFEST_DIR"), "/../../corpus/");
    for file in [
        "sldprt/Pair1/plane_front_blind.SLDPRT",
        "sldprt/Pair1/plane_front_flip.SLDPRT",
        "sldprt/Pair1/plane_right_blind.SLDPRT",
        "sldprt/Pair1/plane_top_blind.SLDPRT",
        "sldprt/Pair2/extrude_start_offset_pos.SLDPRT",
        "sldprt/Pair2/extrude_start_offset_flip.SLDPRT",
        "nist-pmi/sldprt/nist_ftc_06_asme1_rd_sw1802.SLDPRT",
    ] {
        let result = decode(std::fs::read(format!("{root}{file}")).expect("read the corpus file"));
        let rounded = crate::loss::SldprtLossCode::DesignParameterDisplayRounded.kind();
        assert!(
            !result
                .report()
                .losses
                .iter()
                .any(|note| note.code == rounded),
            "{file}: {:#?}",
            result.report().losses
        );
    }
}
