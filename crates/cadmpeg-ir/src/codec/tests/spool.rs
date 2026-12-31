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

fn unedited(result: &DecodeResult) -> EncodeInput<'_> {
    EncodeInput::new(result.ir(), Some(result.source_fidelity())).unedited()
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

#[test]
fn a_spooled_decode_leaves_the_canonical_json_its_content_digest_hashes() {
    let mut result = decode(Some(&MemorySpool));
    let rendering = result
        .take_rendering()
        .expect("the decode renders into its spool");
    let content_digest = rendering.content_digest().clone();
    let mut spooled = Vec::new();
    rendering.into_payload().write_to(&mut spooled).unwrap();
    let canonical = spooled
        .strip_suffix(b"\n")
        .expect("a CADIR file ends a line");
    assert_eq!(content_digest, Sha256Digest::digest(canonical));
    assert_eq!(
        result.source_fidelity().content_digest,
        Some(content_digest)
    );
    assert!(decode(None).take_rendering().is_none());
    assert_eq!(decode(None).source_fidelity(), result.source_fidelity());
}

#[test]
fn a_cadir_plan_writes_the_rendering_its_decode_spooled() {
    let spool = Counted::default();
    let mut result = decode(Some(&spool));
    let held = held_payload(&decode(None));
    let opened = spool.opened.get();
    let rendering = result.take_rendering().unwrap();

    let plan = CadirEncoder
        .plan_rendered(unedited(&result).with_spool(&spool), rendering)
        .unwrap();

    assert_eq!(spool.opened.get(), opened, "the plan renders again");
    assert_eq!(spooled(plan), held);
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
    let mut result = decode(Some(&MemorySpool));
    let rendering = result.take_rendering().unwrap();
    let error = Finding::new(
        Check::ReferentialIntegrity,
        crate::rule_name!("test.fixture-reference"),
        Severity::Error,
        "error".into(),
    );
    let checked = CheckedDecode {
        input: unedited(&result),
        report: ValidationReport {
            findings: vec![error.clone()],
            ..ValidationReport::new(ValidationCoverage::default())
        },
    };
    let spool = Counted::default();

    let plan = CadirEncoder
        .plan_rendered(EncodeInput::checked(&checked).with_spool(&spool), rendering)
        .unwrap();

    assert_eq!(spool.opened.get(), 0, "the plan renders again");
    assert_eq!(plan.carried_errors(), [error]);
    assert_eq!(spooled(plan), held_payload(&result));
}

#[test]
fn a_second_export_of_one_decode_writes_the_bytes_of_the_first() {
    let mut result = decode(Some(&MemorySpool));
    let rendering = result.take_rendering().unwrap();
    assert!(result.take_rendering().is_none());

    let first = CadirEncoder
        .plan_rendered(unedited(&result).with_spool(&MemorySpool), rendering)
        .unwrap();
    let second = CadirEncoder
        .plan(unedited(&result).with_spool(&MemorySpool))
        .unwrap();

    assert_eq!(spooled(second), spooled(first));
}

#[test]
fn a_rendering_writes_only_the_document_of_its_decode() {
    let mut result = decode(Some(&MemorySpool));
    let mut renamed = unit_cube().unwrap();
    renamed.geometry.bodies[0].name = Some("other".into());
    let mut other = decode_document(renamed, Some(&MemorySpool));
    assert_ne!(held_payload(&result), held_payload(&other));

    let planned = |document: &DecodeResult, rendering| {
        CadirEncoder
            .plan_rendered(unedited(document).with_spool(&MemorySpool), rendering)
            .unwrap()
    };
    let (own, foreign) = (
        result.take_rendering().unwrap(),
        other.take_rendering().unwrap(),
    );
    assert_eq!(spooled(planned(&result, foreign)), held_payload(&result));
    assert_eq!(spooled(planned(&other, own)), held_payload(&other));
}

#[test]
fn a_rendering_kept_across_an_edit_is_not_written() {
    let mut result = decode(Some(&MemorySpool));
    let rendering = result.take_rendering().unwrap();
    let (mut ir, _, fidelity) = result.into_parts();
    ir.geometry.bodies[0].name = Some("edited".into());

    let kept = CadirEncoder
        .plan_rendered(
            EncodeInput::new(&ir, Some(&fidelity)).with_spool(&MemorySpool),
            rendering,
        )
        .unwrap();
    let mut fresh = Vec::new();
    CadirEncoder
        .plan(EncodeInput::new(&ir, Some(&fidelity)))
        .unwrap()
        .write_to(&mut fresh)
        .unwrap();

    assert_eq!(spooled(kept), fresh);
}

#[test]
fn a_cadir_plan_without_a_rendering_renders_into_its_spool() {
    let result = decode(None);
    let plan = CadirEncoder
        .plan(unedited(&result).with_spool(&MemorySpool))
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
    let rendering = result.take_rendering().unwrap();
    let mut spooled = Vec::new();
    rendering.into_payload().write_to(&mut spooled).unwrap();
    assert_eq!(spooled, held_payload(&result));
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
