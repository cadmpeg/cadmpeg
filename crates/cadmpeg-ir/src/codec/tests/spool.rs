// SPDX-License-Identifier: Apache-2.0

use std::cell::Cell;

use super::decoded;
use crate::codec::write::{CadirEncoder, CheckedDocument, EncodeInput, Encoder, ExportPlan};
use crate::codec::DecodeResult;
use crate::examples::unit_cube;
use crate::hash::digest::Sha256Digest;
use crate::report::check::{Check, Finding, ValidationCoverage, ValidationReport};
use crate::report::strictness::Strictness;
use crate::report::Severity;
use cadmpeg_core::decode::{
    DecodeArena, DecodeContext, DecodePolicy, MemorySpool, Spool, SpoolStorage,
};

#[derive(Debug, Default)]
struct Counted {
    opened: Cell<usize>,
}

impl Spool for Counted {
    fn open(&self) -> Box<dyn SpoolStorage> {
        self.opened.set(self.opened.get() + 1);
        MemorySpool.open()
    }
}

fn decode_document(ir: crate::CadIr, spool: Option<&dyn Spool>) -> DecodeResult {
    let arena = DecodeArena::new();
    let policy = DecodePolicy::default();
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &policy).unwrap();
    let ctx = match spool {
        Some(spool) => ctx.with_spool(spool),
        None => ctx,
    };
    let result = DecodeResult::from_decoded(
        &ctx,
        decoded(ir),
        crate::format_id!("test"),
        &Strictness::default(),
        crate::codec::ContentDigest::Record,
    )
    .unwrap();
    ctx.finish_session().unwrap();
    result
}

fn decode(spool: Option<&dyn Spool>) -> DecodeResult {
    decode_document(unit_cube().expect("valid unit cube fixture"), spool)
}

fn held_payload(result: &DecodeResult) -> Vec<u8> {
    let plan = CadirEncoder
        .plan(EncodeInput::new(
            result.ir(),
            Some(result.source_fidelity()),
        ))
        .unwrap();
    let mut bytes = Vec::new();
    plan.into_spooled()
        .expect_err("a plan without a spool holds its payload")
        .write_to(&mut bytes)
        .unwrap();
    bytes
}

/// The bytes that `plan` spooled, whose digest is the one the payload states.
fn spooled(plan: ExportPlan) -> Vec<u8> {
    let (_, payload) = plan.into_spooled().expect("the plan spools its payload");
    let stated = payload.sha256().clone();
    let mut bytes = Vec::new();
    payload.write_to(&mut bytes).unwrap();
    assert_eq!(stated, Sha256Digest::digest(&bytes));
    bytes
}

/// The file that the decode of `result` spooled, which its first CADIR export
/// writes without a rendering of its own.
fn rendering(result: &DecodeResult) -> Vec<u8> {
    let spool = Counted::default();
    let plan = CadirEncoder
        .plan(EncodeInput::of_decode(result).with_spool(&spool))
        .unwrap();
    assert_eq!(spool.opened.get(), 0, "the plan renders again");
    spooled(plan)
}

#[test]
fn a_spooled_decode_leaves_the_canonical_json_its_content_digest_hashes() {
    let result = decode(Some(&MemorySpool));
    let spooled = rendering(&result);
    let canonical = spooled
        .strip_suffix(b"\n")
        .expect("a CADIR file ends a line");
    assert_eq!(
        result.source_fidelity().content_digest,
        Some(Sha256Digest::digest(canonical))
    );
    assert_eq!(decode(None).source_fidelity(), result.source_fidelity());
}

#[test]
fn a_cadir_plan_writes_the_rendering_its_decode_spooled() {
    let result = decode(Some(&MemorySpool));
    assert_eq!(rendering(&result), held_payload(&decode(None)));
}

struct CheckedDecode<'a> {
    input: EncodeInput<'a>,
    report: ValidationReport,
}

impl CheckedDocument for CheckedDecode<'_> {
    fn input(&self) -> EncodeInput<'_> {
        self.input
    }

    fn report(&self) -> &ValidationReport {
        &self.report
    }
}

#[test]
fn a_plan_that_writes_a_rendering_carries_the_errors_of_the_check() {
    let result = decode(Some(&MemorySpool));
    let error = Finding::new(
        Check::ReferentialIntegrity,
        crate::rule_name!("test.fixture-reference"),
        Severity::Error,
        "error".into(),
    );
    let checked = CheckedDecode {
        input: EncodeInput::of_decode(&result),
        report: ValidationReport {
            findings: vec![error.clone()],
            ..ValidationReport::new(ValidationCoverage::default())
        },
    };
    let spool = Counted::default();

    let plan = CadirEncoder
        .plan(EncodeInput::checked(&checked).with_spool(&spool))
        .unwrap();

    assert_eq!(spool.opened.get(), 0, "the plan renders again");
    assert_eq!(plan.carried_errors(), [error]);
    assert_eq!(spooled(plan), held_payload(&result));
}

#[test]
fn a_second_export_of_one_decode_writes_the_bytes_of_the_first() {
    let result = decode(Some(&MemorySpool));
    let first = rendering(&result);
    let second = CadirEncoder
        .plan(EncodeInput::of_decode(&result).with_spool(&MemorySpool))
        .unwrap();
    assert_eq!(spooled(second), first);
}

#[test]
fn a_changed_decode_writes_the_document_it_holds() {
    let mut result = decode(Some(&MemorySpool));
    let decoded = held_payload(&result);
    result.ir_mut().geometry.bodies[0].name = Some("edited".into());
    let edited = held_payload(&result);
    assert_ne!(edited, decoded);

    let input = EncodeInput::of_decode(&result);
    assert!(!input.is_unedited());
    let plan = CadirEncoder.plan(input.with_spool(&MemorySpool)).unwrap();
    assert_eq!(spooled(plan), edited);
}

/// The decode found its document within the bounds of §2.5, which says
/// nothing of a record that the document gained since.
#[test]
fn a_stream_of_a_changed_decode_measures_the_document_again() {
    let mut result = decode(None);
    super::add_procedural_curve(result.ir_mut(), "deep", None, Some(super::deep_line()));
    let limits = cadmpeg_core::decode::ResourceLimits::service();
    let held = CadirEncoder
        .plan(EncodeInput::new(result.ir(), Some(result.source_fidelity())).with_limits(limits))
        .unwrap();
    let streamed = CadirEncoder
        .plan_stream(EncodeInput::of_decode(&result).with_limits(limits))
        .unwrap();
    assert_eq!(streamed.report(), held.report());
    assert!(!held.report().losses.is_empty());
    let (mut held_bytes, mut streamed_bytes) = (Vec::new(), Vec::new());
    held.write_to(&mut held_bytes).unwrap();
    streamed.write_to(&mut streamed_bytes).unwrap();
    assert_eq!(streamed_bytes, held_bytes);
}

#[test]
fn a_cadir_plan_without_a_rendering_renders_into_its_spool() {
    let result = decode(None);
    let plan = CadirEncoder
        .plan(EncodeInput::of_decode(&result).with_spool(&MemorySpool))
        .unwrap();
    assert_eq!(spooled(plan), held_payload(&result));
}

#[test]
fn a_spooled_decode_that_gives_up_a_record_leaves_the_json_of_the_document_it_returns() {
    let mut ir = unit_cube().unwrap();
    super::add_procedural_curve(&mut ir, "deep", None, Some(super::deep_line()));
    let mut result = super::decode_result(ir);
    let spool = Counted::default();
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

    assert!(spool.opened.get() > 1, "the decode gives up no record");
    assert_eq!(rendering(&result), held_payload(&result));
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
