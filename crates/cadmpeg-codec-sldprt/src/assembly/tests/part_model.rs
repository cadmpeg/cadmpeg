// SPDX-License-Identifier: Apache-2.0

use crate::assembly::project;
use crate::loss::SldprtLossCode;

use super::{ctx, decoded_without_a_model, tree};

fn remaining_part_losses(decoded: &cadmpeg_ir::codec::Decoded) -> usize {
    let absent = crate::assembly::PART_MODEL_ABSENT.map(SldprtLossCode::kind);
    decoded
        .body
        .losses
        .iter()
        .filter(|loss| absent.contains(&loss.code))
        .count()
}
#[test]
fn an_assembly_without_its_own_parasolid_model_retires_the_part_model_losses() {
    let mut decoded = decoded_without_a_model();
    project(&ctx(), &tree())
        .expect("project")
        .apply(
            &ctx(),
            cadmpeg_ir::codec::Codec::native_token(&crate::SldprtCodec),
            &mut decoded,
        )
        .expect("apply");
    assert_eq!(remaining_part_losses(&decoded), 0);
    assert_eq!(decoded.ir.model.occurrences.len(), 5);
}
#[test]
fn an_assembly_with_its_own_parasolid_stream_keeps_the_part_model_losses() {
    let mut decoded = decoded_without_a_model();
    let mut projection = project(&ctx(), &tree()).expect("project");
    projection.carries_parasolid = true;
    projection
        .apply(
            &ctx(),
            cadmpeg_ir::codec::Codec::native_token(&crate::SldprtCodec),
            &mut decoded,
        )
        .expect("apply");
    assert_eq!(remaining_part_losses(&decoded), 3);
}
