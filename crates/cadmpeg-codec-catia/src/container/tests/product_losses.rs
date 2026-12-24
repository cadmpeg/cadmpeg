// SPDX-License-Identifier: Apache-2.0
//! The losses of a product, which has no body of its own.

use std::io::Cursor;

use cadmpeg_ir::codec::{Codec, DecodeOptions};
use cadmpeg_ir::report::Severity;

use super::{framed_declaration_payload, synthetic_outer_v5};
use crate::loss::CatiaLossCode;
use crate::test_support::test_product;
use crate::CatiaCodec;

/// The marker of a record family in a product is an accidental byte sequence
/// or the carrier of a connector.
#[test]
fn a_product_states_no_loss_for_a_body_and_a_part_design() {
    for marker in [
        &[0u8, 0, 0][..],
        &[0xa9, 0x03, 0x00, 0x00],
        &[0xe5, 0x0d, 0x03, 0xc8],
    ] {
        let mut data = framed_declaration_payload(&[("CATMechProdCont", "CATProdCont", [1; 4])]);
        data.extend(test_product::stream(test_product::frame()));
        data.extend_from_slice(marker);
        let decoded = CatiaCodec
            .decode(
                &mut Cursor::new(synthetic_outer_v5(&[("Data", &data)])),
                &DecodeOptions::default(),
            )
            .expect("decode product");
        let losses = &decoded.report().losses;
        assert!(losses
            .iter()
            .any(|loss| loss.code == CatiaLossCode::AssemblyInstancePartNumberAssumed.kind()));
        let wrong = losses
            .iter()
            .filter(|loss| loss.severity == Severity::Blocking)
            .collect::<Vec<_>>();
        assert!(wrong.is_empty(), "{marker:02x?}: {wrong:?}");
    }
}
