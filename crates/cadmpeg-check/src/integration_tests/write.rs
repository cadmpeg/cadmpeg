// SPDX-License-Identifier: Apache-2.0

use crate::validate::validate_neutral;
use cadmpeg_ir::codec::write::Encoder;
use cadmpeg_ir::codec::write::{CadirEncoder, EncodeInput};
use cadmpeg_ir::examples::directed_subd_sum;

#[test]
fn cadir_encoder_census_matches_validation_counts() {
    let ir = directed_subd_sum().unwrap();
    let validation_counts = validate_neutral(&ir)
        .expect("validate the neutral model")
        .entity_counts;
    let plan = CadirEncoder
        .plan(EncodeInput::new(&ir, None))
        .expect("plan CADIR export");

    assert_eq!(plan.report().census.counts, validation_counts);
}
