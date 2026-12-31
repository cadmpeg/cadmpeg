// SPDX-License-Identifier: Apache-2.0
//! STEP conversion along the path `cadmpeg convert --to step` takes.
//!
//! The CLI decodes in one session, validates the neutral model and the F3D
//! native namespace in a second session sized from the input, plans the
//! inherited STEP target, refuses error findings the output would carry, and
//! then writes the plan.

use cadmpeg_check::validate::validate_neutral_with_source_fidelity_for_decode;
use cadmpeg_codec_step::StepCodec;
use cadmpeg_core::decode::{u64_from_index, DecodeArena, DecodeContext, DecodePolicy};
use cadmpeg_ir::codec::write::{CheckedDocument, EncodeInput, Encoder};
use cadmpeg_ir::codec::Codec;
use cadmpeg_ir::report::check::ValidationReport;
use cadmpeg_ir::report::decode::DecodeReport;
use cadmpeg_ir::CadIr;

use crate::F3dCodec;

pub(crate) struct StepConversion {
    pub(crate) ir: CadIr,
    pub(crate) decode: DecodeReport,
    pub(crate) step: Vec<u8>,
}

pub(crate) struct Checked<'a> {
    pub(crate) input: EncodeInput<'a>,
    pub(crate) report: ValidationReport,
}

impl CheckedDocument for Checked<'_> {
    fn input(&self) -> EncodeInput<'_> {
        self.input
    }

    fn report(&self) -> &ValidationReport {
        &self.report
    }
}

pub(crate) fn convert_to_step(bytes: &[u8]) -> StepConversion {
    let policy = DecodePolicy::default();
    let arena = DecodeArena::new();
    let (ctx, root) =
        DecodeContext::from_root_bytes(bytes, &arena, &policy).expect("acquire the archive");
    let decoded = F3dCodec.decode_with_context(
        &ctx,
        root,
        &cadmpeg_ir::report::strictness::Strictness::default(),
        cadmpeg_ir::codec::ContentDigest::Record,
    );
    ctx.finish_session().expect("the decode session closes");
    let (ir, decode, fidelity) = decoded
        .unwrap_or_else(|error| panic!("decode refused: {error:?}"))
        .into_parts();

    let arena = DecodeArena::new();
    let ctx = DecodeContext::for_loaded_input(&arena, &policy, u64_from_index(bytes.len()))
        .expect("validation session");
    let mut validation = validate_neutral_with_source_fidelity_for_decode(&ctx, &ir, &fidelity)
        .expect("neutral validation");
    validation.findings.extend(
        F3dCodec
            .validate_native(&ctx, &ir, None)
            .expect("native validation"),
    );
    ctx.finish_session().expect("the validation session closes");

    let checked = Checked {
        input: EncodeInput::new(&ir, Some(&fidelity)),
        report: validation,
    };
    let plan = StepCodec::default()
        .plan(EncodeInput::checked(&checked))
        .expect("plan the STEP export");
    let carried = plan.carried_errors();
    assert!(carried.is_empty(), "the export carries errors: {carried:?}");
    let mut step = Vec::new();
    plan.write_to(&mut step).expect("write the STEP export");
    StepConversion { ir, decode, step }
}
