// SPDX-License-Identifier: Apache-2.0
//! Round-trip test entry points, one per write path.
//!
//! A codec that retains its source bytes answers "write this document" two ways:
//! it copies the retained bytes out when the document is unchanged since the
//! decode that recorded its content digest, and it runs the writer otherwise. A test
//! spelled decode, encode, compare bytes reads the same at the call site in both
//! cases, and over an unedited document it always takes the copy. It then passes
//! no matter what the writer does, because the writer never ran.
//!
//! There are exactly three entry points here, one per way the question can be
//! asked:
//!
//! - [`verbatim_replay_holds`] covers the copy. It asserts the copy happened and
//!   that the copy is faithful, and that the report carries
//!   `export:source.carried` exactly when the decode kept bytes it did not
//!   decode. It says nothing about the writer.
//! - [`semantic_roundtrip`] covers the writer with the content digest replaced,
//!   so the copy is not available, and asserts the copy did not happen.
//! - [`mutation_roundtrip`] covers the writer with the content digest left in
//!   place and a value edited, which is how a user reaches it. It asserts the write
//!   path the caller named.
//!
//! Each names the path it covers, so choosing wrong is an assertion-time event.
//! There is deliberately no path-agnostic entry point. One would be the trap
//! this module exists to close.
//!
//! ## Why the third one is not the trap
//!
//! Replacing the content digest and editing a value both deny the copy, but
//! they are not the same test and one does not subsume the other. Replacing
//! the digest asks a codec what it writes for a document it must treat as
//! edited although no value moved; a codec that writes only edits it can
//! locate answers by refusing, and its writer is then unreachable from that
//! helper. Editing a value asks what the writer produces for a document that
//! differs from the retained bytes in one known place, which is the only
//! question whose answer can be checked against the edit.
//!
//! This crate also owns the golden harness in [`crate::golden`]. Both helpers
//! are test-only and must not be depended on by production builds.

use cadmpeg_ir::codec::write::EncodeError;

use cadmpeg_core::dialect::DialectId;
use cadmpeg_core::target::TargetDescriptor;
use cadmpeg_ir::codec::write::{target::TargetRequest, EncodeInput, Encoder};
use cadmpeg_ir::codec::{Codec, DecodeOptions};
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::report::export::{ExportReport, WritePath};

/// Encodes an unedited decode of `fixture` and asserts the encoder replayed the
/// retained bytes verbatim, producing `fixture` again.
///
/// Proves container fidelity (retained image, integrity, matching content digest).
/// Does not exercise the writer; use [`semantic_roundtrip`] for that. A decode
/// that marks a retained record `untyped` replays too, and the report says so
/// with `export:source.carried`.
///
/// # Panics
///
/// Panics when the decode or the encode fails, when the encoder took any path
/// other than [`WritePath::VerbatimReplay`], when the replayed bytes differ
/// from `fixture`, when the report names a value that the replay did not write,
/// or when the report carries `export:source.carried` and the decode marks no
/// retained record `untyped`, or the reverse.
pub fn verbatim_replay_holds<C>(codec: &C, label: &str, fixture: &[u8]) -> ExportReport
where
    C: Codec + Encoder,
{
    let decoded = crate::EditableDecodeResult::from(
        Codec::decode(
            codec,
            &mut std::io::Cursor::new(fixture.to_vec()),
            &DecodeOptions::default(),
        )
        .unwrap_or_else(|error| panic!("{label}: decode failed: {error}")),
    );
    let untyped = !decoded.source_fidelity().unrepresented().is_empty();
    let plan = Encoder::plan(
        codec,
        EncodeInput::new(decoded.ir(), Some(decoded.source_fidelity())),
    )
    .unwrap_or_else(|error| panic!("{label}: plan failed: {error}"));
    let path = plan.report().write_path().clone();
    let mut written = Vec::new();
    let report = plan
        .write_to(&mut written)
        .unwrap_or_else(|error| panic!("{label}: write failed: {error}"));
    assert!(
        matches!(path, WritePath::VerbatimReplay { .. }),
        "{label}: this fixture was expected to replay its retained bytes, but the encoder took the {path} path; \
         a byte comparison here would not describe the replay it claims to cover"
    );
    assert!(
        written == fixture,
        "{label}: verbatim replay produced different bytes: {}",
        describe_byte_difference("fixture", fixture, &written)
    );
    let lost = report
        .losses
        .iter()
        .filter(|loss| {
            loss.code.namespace() == "export"
                && [
                    "value.unwritable",
                    "evaluation.missing",
                    "evaluation.stale",
                    "product.omitted",
                ]
                .contains(&loss.code.local_code())
        })
        .collect::<Vec<_>>();
    assert!(
        lost.is_empty(),
        "{label}: the output is the source file, but the report names lost values: {lost:?}"
    );
    assert_eq!(
        reports_carried_source(&report),
        untyped,
        "{label}: the report must carry export:source.carried exactly when the decode marks a \
         retained record `untyped`"
    );
    report
}

/// Whether `report` carries `export:source.carried`: the written file holds
/// bytes the decode kept without decoding.
#[must_use]
pub fn reports_carried_source(report: &ExportReport) -> bool {
    report
        .losses
        .iter()
        .any(|loss| loss.code.namespace() == "export" && loss.code.local_code() == "source.carried")
}

/// What the writer did when it was denied the verbatim-replay shortcut.
#[derive(Debug)]
pub enum SemanticOutcome {
    /// The writer ran and produced bytes.
    Written {
        /// The encoder's report, whose `write_path` is not
        /// [`WritePath::VerbatimReplay`].
        report: Box<ExportReport>,
        /// The bytes the writer produced.
        bytes: Vec<u8>,
    },
    /// The encoder refused.
    Refused {
        /// The refusal error.
        error: EncodeError,
    },
}

/// Decodes `fixture`, replaces the sidecar's content digest with one no
/// document has, encodes it, and hands the outcome to `check`.
///
/// The replaced digest denies verbatim replay without editing the document:
/// the encoder reads the document as edited and must write or refuse; it must
/// not copy. Codec digests stay so writers that need them can still plan.
///
/// # Panics
///
/// Panics when the decode fails, when the decode's content digest does not
/// match its document, when the write fails after planning succeeded, or when
/// the encoder still took [`WritePath::VerbatimReplay`].
pub fn semantic_roundtrip<C>(
    codec: &C,
    label: &str,
    fixture: &[u8],
    check: impl FnOnce(&SemanticOutcome),
) where
    C: Codec + Encoder,
{
    let decoded = Codec::decode(
        codec,
        &mut std::io::Cursor::new(fixture.to_vec()),
        &DecodeOptions::default(),
    )
    .unwrap_or_else(|error| panic!("{label}: decode failed: {error}"));
    let (ir, _decode_report, mut source_fidelity) = decoded.into_parts();
    let arena = cadmpeg_core::decode::DecodeArena::new();
    let policy = cadmpeg_core::decode::DecodePolicy::default();
    let ctx = cadmpeg_core::decode::DecodeContext::new(
        &arena,
        &policy,
        cadmpeg_core::decode::DecodeDepth::Design,
    );
    assert!(
        !source_fidelity
            .edited(&ctx, &ir)
            .unwrap_or_else(|error| panic!("{label}: content digest: {error}")),
        "{label}: the decode's content digest does not match its document, so replacing it cannot \
         force the semantic path; this helper would report whatever the encoder happened to do"
    );
    source_fidelity.content_digest = None;
    let written = match Encoder::plan(codec, EncodeInput::new(&ir, Some(&source_fidelity))) {
        Ok(plan) => {
            let path = plan.report().write_path().clone();
            let mut bytes = Vec::new();
            let report = plan
                .write_to(&mut bytes)
                .unwrap_or_else(|error| panic!("{label}: write failed: {error}"));
            Ok((path, report, bytes))
        }
        Err(error) => Err(error),
    };
    let outcome = match written {
        Ok((path, report, bytes)) => {
            assert!(
                !matches!(path, WritePath::VerbatimReplay { .. }),
                "{label}: the content digest was replaced, so the encoder could not show the retained bytes \
                 still describe this document, yet it replayed them"
            );
            SemanticOutcome::Written {
                report: Box::new(report),
                bytes,
            }
        }
        Err(error) => SemanticOutcome::Refused { error },
    };
    check(&outcome);
}

/// What the writer did for a document that was edited with its content digest left in
/// place.
#[derive(Debug)]
pub enum MutationOutcome {
    /// The writer ran and produced bytes.
    Written {
        /// The document that was written with the mutation applied.
        edited: Box<CadIr>,
        /// The bytes the writer produced.
        bytes: Vec<u8>,
        /// The export report the plan stated for those bytes.
        report: Box<ExportReport>,
    },
    /// The encoder refused the edit.
    Refused {
        /// The refusal error.
        error: EncodeError,
    },
}

/// Which write path a mutation round trip demands.
///
/// A replay copies the retained bytes and would discard the edit, so this helper
/// cannot be asked for it and the variant does not exist.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExpectedWritePath {
    /// The writer rewrote part of a container it did not author in full.
    Patched,
    /// The writer authored every output byte from neutral IR.
    Synthesized,
}

impl ExpectedWritePath {
    /// Whether `path` is the write path this value names.
    #[must_use]
    pub fn describes(self, path: &WritePath) -> bool {
        match self {
            Self::Patched => matches!(path, WritePath::Patched { .. }),
            Self::Synthesized => matches!(path, WritePath::Synthesized { .. }),
        }
    }
}

impl std::fmt::Display for ExpectedWritePath {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Patched => "patched",
            Self::Synthesized => "synthesized",
        })
    }
}

/// Decodes `fixture`, applies `mutate` to the decoded document, encodes it with
/// the content digest left in place, and hands the outcome to `check`.
///
/// Returns whether `mutate` reported an edit. Keeps the content digest and changes a
/// value; `check` can decode the output and demand that change back.
///
/// # Panics
///
/// Panics when the decode fails, when `mutate` reports an edit that left the
/// document equal to the decode, when the write fails after planning
/// succeeded, or when the encoder took a write path other than
/// `expected_path`.
pub fn mutation_roundtrip<C>(
    codec: &C,
    label: &str,
    fixture: &[u8],
    expected_path: ExpectedWritePath,
    mutate: impl FnOnce(&mut CadIr) -> bool,
    check: impl FnOnce(&MutationOutcome),
) -> bool
where
    C: Codec + Encoder,
{
    let decoded = Codec::decode(
        codec,
        &mut std::io::Cursor::new(fixture.to_vec()),
        &DecodeOptions::default(),
    )
    .unwrap_or_else(|error| panic!("{label}: decode failed: {error}"));
    let (mut edited, _decode_report, source_fidelity) = decoded.into_parts();
    let baseline = edited.clone();
    if !mutate(&mut edited) {
        return false;
    }
    assert!(
        edited != baseline,
        "{label}: the mutation reported an edit but left the document equal to the decode, so the encoder \
         would still be free to replay its retained bytes and this test would describe nothing"
    );
    let written = match Encoder::plan(codec, EncodeInput::new(&edited, Some(&source_fidelity))) {
        Ok(plan) => {
            let mut bytes = Vec::new();
            let report = plan
                .write_to(&mut bytes)
                .unwrap_or_else(|error| panic!("{label}: write failed: {error}"));
            Ok((report, bytes))
        }
        Err(error) => Err(error),
    };
    let outcome = match written {
        Ok((report, bytes)) => {
            let path = report.write_path();
            assert!(
                expected_path.describes(path),
                "{label}: the document was edited, so the encoder was expected to write by the \
                 {expected_path} path, but it took the {path} path"
            );
            MutationOutcome::Written {
                edited: Box::new(edited),
                bytes,
                report: Box::new(report),
            }
        }
        Err(error) => MutationOutcome::Refused { error },
    };
    check(&outcome);
    true
}

/// Assert the synthesis invariant of a writer: for each of `targets`, the
/// primary dialect that a decode of the written bytes classifies is the one the
/// export report names as its target. The bytes are read back through the
/// classifier the codec uses on any other input.
#[track_caller]
pub fn synthesized_targets_re_decode<T: std::fmt::Debug>(
    codec: &(impl Codec + Encoder),
    ir: &CadIr,
    targets: impl IntoIterator<Item = (T, TargetDescriptor)>,
) {
    for (target, descriptor) in targets {
        let plan = Encoder::plan(
            codec,
            EncodeInput::new(ir, None).with_target(TargetRequest::Explicit(descriptor.id.as_str())),
        )
        .unwrap_or_else(|error| panic!("{target:?} is a catalog row, got {error}"));
        let claimed =
            crate::wire::field_or_default::<Option<DialectId>>(plan.report(), "identity/target")
                .expect("a synthesis write always names its target");
        let mut written = Vec::new();
        plan.write_to(&mut written).expect("the plan writes");

        let decoded = codec
            .decode(
                &mut std::io::Cursor::new(written),
                &DecodeOptions::default(),
            )
            .unwrap_or_else(|error| panic!("{target:?} output must decode, got {error}"));
        let classified = decoded
            .report()
            .dialects()
            .unwrap_or_else(|| panic!("{target:?} output must classify a host dialect"))
            .primary()
            .dialect()
            .clone();
        assert_eq!(
            classified, claimed,
            "{target:?}: the report claims {claimed} but the bytes are {classified}"
        );
    }
}

/// Locates the first differing byte, or the length disagreement when one side is
/// a prefix of the other. `name` says what holds the expected bytes.
#[must_use]
pub fn describe_byte_difference(name: &str, expected: &[u8], actual: &[u8]) -> String {
    match expected
        .iter()
        .zip(actual)
        .position(|(left, right)| left != right)
    {
        Some(offset) => format!(
            "first difference at offset {offset}: {name} 0x{:02x}, written 0x{:02x} (lengths {} and {})",
            expected[offset],
            actual[offset],
            expected.len(),
            actual.len()
        ),
        None => format!(
            "one side is a prefix of the other (lengths {} and {})",
            expected.len(),
            actual.len()
        ),
    }
}
