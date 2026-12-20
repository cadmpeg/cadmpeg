// SPDX-License-Identifier: Apache-2.0

use std::cell::{Cell, RefCell};

use super::decoded;
use crate::codec::write::{CadirEncoder, EncodeInput, Encoder};
use crate::codec::DecodeResult;
use crate::examples::unit_cube;
use crate::hash::digest::Sha256Digest;
use crate::report::strictness::Strictness;
use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy, Spool};

#[derive(Debug, Default)]
struct Recorded {
    bytes: RefCell<Vec<u8>>,
    restarts: Cell<usize>,
}

impl Spool for Recorded {
    fn restart(&self) {
        self.bytes.borrow_mut().clear();
        self.restarts.set(self.restarts.get() + 1);
    }

    fn append(&self, bytes: &[u8]) {
        self.bytes.borrow_mut().extend_from_slice(bytes);
    }
}

fn decode(spool: Option<&dyn Spool>) -> DecodeResult {
    let arena = DecodeArena::new();
    let policy = DecodePolicy::default();
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &policy).unwrap();
    let ctx = match spool {
        Some(spool) => ctx.with_spool(spool),
        None => ctx,
    };
    let result = DecodeResult::from_decoded(
        &ctx,
        decoded(unit_cube().expect("valid unit cube fixture")),
        crate::format_id!("test"),
        &Strictness::default(),
    )
    .unwrap();
    ctx.finish_session().unwrap();
    result
}

/// The payload of a CADIR plan that holds it.
fn held_payload(result: &DecodeResult) -> Vec<u8> {
    let plan = CadirEncoder
        .plan(EncodeInput::new(
            result.ir(),
            Some(result.source_fidelity()),
        ))
        .unwrap();
    assert_eq!(plan.spooled(), None);
    let mut bytes = Vec::new();
    plan.write_to(&mut bytes).unwrap();
    bytes
}

#[test]
fn a_spooled_decode_leaves_the_canonical_json_its_content_digest_hashes() {
    let spool = Recorded::default();
    let result = decode(Some(&spool));
    let rendering = result
        .rendering()
        .expect("the decode renders into its spool");
    let spooled = spool.bytes.borrow().clone();
    assert_eq!(
        result.source_fidelity().content_digest,
        Some(Sha256Digest::digest(&spooled))
    );
    assert_eq!(rendering.content_digest(), Sha256Digest::digest(&spooled));
    assert_eq!(decode(None).rendering(), None);
    assert_eq!(decode(None).source_fidelity(), result.source_fidelity());
}

#[test]
fn a_cadir_plan_writes_the_rendering_its_decode_spooled() {
    let spool = Recorded::default();
    let result = decode(Some(&spool));
    let held = held_payload(&decode(None));
    let restarts = spool.restarts.get();

    let plan = CadirEncoder
        .plan(
            EncodeInput::new(result.ir(), Some(result.source_fidelity()))
                .with_spool(&spool, result.rendering()),
        )
        .unwrap();

    assert_eq!(spool.restarts.get(), restarts, "the plan renders again");
    assert_eq!(*spool.bytes.borrow(), held);
    assert_eq!(plan.spooled(), Some(&Sha256Digest::digest(&held)));
    let mut written = Vec::new();
    plan.write_to(&mut written).unwrap();
    assert!(written.is_empty());
}

#[test]
fn a_cadir_plan_without_a_rendering_renders_into_its_spool() {
    let result = decode(None);
    let held = held_payload(&result);
    let spool = Recorded::default();
    spool.append(b"stale bytes");

    let plan = CadirEncoder
        .plan(
            EncodeInput::new(result.ir(), Some(result.source_fidelity())).with_spool(&spool, None),
        )
        .unwrap();

    assert_eq!(*spool.bytes.borrow(), held);
    assert_eq!(plan.spooled(), Some(&Sha256Digest::digest(&held)));
}

#[test]
fn a_spooled_decode_that_gives_up_a_record_leaves_the_json_of_the_document_it_returns() {
    let mut ir = unit_cube().unwrap();
    super::add_procedural_curve(&mut ir, "deep", None, Some(super::deep_line()));
    let mut result = super::decode_result(ir);
    let spool = Recorded::default();
    let arena = DecodeArena::new();
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::service()).unwrap();
    let ctx = ctx.with_spool(&spool);
    result
        .record_content_digest(
            &ctx,
            crate::format_id!("test"),
            super::ContentDigest::Record,
        )
        .unwrap();

    assert!(spool.restarts.get() > 1, "the decode gives up no record");
    let spooled = spool.bytes.borrow().clone();
    assert_eq!(
        result
            .rendering()
            .map(crate::hash::Rendering::content_digest),
        Some(Sha256Digest::digest(&spooled))
    );
    let mut held = held_payload(&result);
    assert_eq!(held.pop(), Some(b'\n'));
    assert_eq!(spooled, held);
}

#[test]
fn a_cadir_stream_plan_matches_held_and_refuses_before_writing_bytes() {
    let result = decode(None);
    let held = held_payload(&result);
    let mut streamed = Vec::new();
    let stream_plan = CadirEncoder
        .plan_stream(EncodeInput::new(
            result.ir(),
            Some(result.source_fidelity()),
        ))
        .unwrap();
    let stream_report = stream_plan.write_to(&mut streamed).unwrap();
    assert_eq!(streamed, held);

    let held_report = CadirEncoder
        .plan(EncodeInput::new(
            result.ir(),
            Some(result.source_fidelity()),
        ))
        .unwrap()
        .report()
        .clone();
    assert_eq!(stream_report, held_report);

    // Owned/modified document path (deep curve restated/dropped by bounds)
    let mut deep_ir = unit_cube().unwrap();
    super::add_procedural_curve(&mut deep_ir, "deep", None, Some(super::deep_line()));
    let deep_held_plan = CadirEncoder
        .plan(
            EncodeInput::new(&deep_ir, None)
                .with_limits(cadmpeg_core::decode::ResourceLimits::service()),
        )
        .unwrap();
    let deep_held_report = deep_held_plan.report().clone();
    let mut deep_held = Vec::new();
    deep_held_plan.write_to(&mut deep_held).unwrap();

    let deep_stream_plan = CadirEncoder
        .plan_stream(
            EncodeInput::new(&deep_ir, None)
                .with_limits(cadmpeg_core::decode::ResourceLimits::service()),
        )
        .unwrap();
    let mut deep_streamed = Vec::new();
    let deep_stream_report = deep_stream_plan.write_to(&mut deep_streamed).unwrap();
    assert_eq!(deep_streamed, deep_held);
    assert_eq!(deep_stream_report, deep_held_report);

    // Strictness refusal must happen in plan_stream before any bytes are written.
    let strict = Strictness::default().with_code("export:value.unwritable");
    let refused = CadirEncoder.plan_stream(
        EncodeInput::new(&deep_ir, None)
            .with_limits(cadmpeg_core::decode::ResourceLimits::service())
            .with_strictness(&strict),
    );
    assert!(matches!(
        refused,
        Err(crate::codec::write::EncodeError::StrictRejected(_))
    ));
}
