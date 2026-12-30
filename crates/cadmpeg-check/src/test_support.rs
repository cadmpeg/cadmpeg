// SPDX-License-Identifier: Apache-2.0
//! Shared fixtures for `#[cfg(test)]` suites.

use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};
use cadmpeg_core::CodecError;
use cadmpeg_ir::report::check::{Check, Finding};

pub(crate) fn findings_under(
    ir: &cadmpeg_ir::CadIr,
    policy: &DecodePolicy,
    check: Check,
) -> Result<Vec<Finding>, CodecError> {
    let arena = DecodeArena::new();
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, policy).unwrap();
    let report = crate::validate::validate_neutral_for_decode(&ctx, ir);
    ctx.finish_session().unwrap();
    Ok(report?
        .findings
        .into_iter()
        .filter(|finding| finding.check == check)
        .collect())
}
