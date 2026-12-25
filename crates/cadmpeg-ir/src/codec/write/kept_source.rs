// SPDX-License-Identifier: Apache-2.0
//! The source file that the fidelity of a document keeps, as a writer reads
//! it, and the reading of a file that a writer made (docs/cadir-v11.md §3.4,
//! Paths).

use std::cell::OnceCell;

use cadmpeg_core::decode::{
    u64_from_index, DecodeArena, DecodeContext, DecodePolicy, ResourceLimit, ResourceLimits, View,
};
use cadmpeg_core::CodecError;

use super::target::ResolvedWrite;
use super::{Consumption, EncodeInput, ExportBody};
use crate::codec::{DecodeFailure, DecodeResult, Decoded, FormatId};
use crate::report::strictness::Strictness;

/// The source file that the fidelity of a document keeps.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KeptSource<'a> {
    /// The fidelity keeps no record of the file, or one without its bytes.
    Unavailable,
    /// The document is the one that the decode of these bytes returned.
    Unedited(&'a [u8]),
    /// The document was changed after the decode of these bytes, or no digest
    /// states that it was not.
    Edited(&'a [u8]),
}

impl<'a> EncodeInput<'a> {
    /// The bytes of the source file that the fidelity keeps as `record`.
    #[must_use]
    pub fn kept_image(&self, record: &str) -> Option<&'a [u8]> {
        self.fidelity?.retained_record(record)?.data()
    }

    /// The source file that the fidelity keeps as `record`, and whether the
    /// document is the one its decode returned ([`Self::edited`]).
    ///
    /// # Errors
    ///
    /// A session ceiling of `ctx` ran out.
    pub fn kept_source(
        &self,
        ctx: &DecodeContext<'_>,
        record: &str,
    ) -> Result<KeptSource<'a>, CodecError> {
        let Some(image) = self.kept_image(record) else {
            return Ok(KeptSource::Unavailable);
        };
        Ok(if self.edited(ctx)? {
            KeptSource::Edited(image)
        } else {
            KeptSource::Unedited(image)
        })
    }

    /// How a write that `target` lets start without the source file consumes
    /// the fidelity: the file it keeps as `record` is unavailable to a target
    /// that the `format` source does not contradict, and of no use to another.
    #[must_use]
    pub fn without_source(
        &self,
        target: &ResolvedWrite<'_>,
        record: &str,
        format: &str,
    ) -> Consumption {
        if target.source_preservation_eligible() && self.kept_image(record).is_none() {
            Consumption::source_unavailable(format)
        } else {
            Consumption::NotConsumed
        }
    }
}

impl Consumption {
    /// The fidelity keeps no bytes of its `format` source file.
    #[must_use]
    pub fn source_unavailable(format: &str) -> Self {
        Self::Degraded {
            reason: format!("the source fidelity holds no {format} source image"),
        }
    }

    /// The document is no longer the one that the decode of its `format`
    /// source file returned.
    #[must_use]
    pub fn source_edited(format: &str) -> Self {
        Self::Degraded {
            reason: format!(
                "the document changed after the decode of its {format} source image, which is \
                 not replayed"
            ),
        }
    }
}

/// The file of a document whose patch of the kept source leaves edits out:
/// `new`, which holds every edit, or else `patched` with a note that says why
/// no new file was made. `declined` names the edits that the patch leaves out.
///
/// # Errors
///
/// A session ceiling ran out, or `patched` gives no file.
pub fn new_or_patched(
    declined: String,
    new: impl FnOnce(Consumption) -> Result<ExportBody, CodecError>,
    patched: impl FnOnce() -> Result<ExportBody, CodecError>,
) -> Result<ExportBody, CodecError> {
    match new(Consumption::Degraded { reason: declined }) {
        Err(error) if !matches!(error, CodecError::ResourceLimit(_)) => {
            let mut body = patched()?;
            body.notes.push(format!(
                "generation from the neutral model does not write this document: {error}"
            ));
            Ok(body)
        }
        written => written,
    }
}

/// Why a kept source did not read.
#[derive(Debug, Clone)]
pub enum ReadFailure {
    /// A resource ceiling refused the read.
    Resource(ResourceLimit),
    /// The bytes do not read as the format states them.
    Malformed(String),
    /// The codec does not read what the bytes hold.
    NotImplemented(String),
}

impl From<CodecError> for ReadFailure {
    fn from(error: CodecError) -> Self {
        match error {
            CodecError::ResourceLimit(limit) => Self::Resource(limit),
            CodecError::Malformed(message) => Self::Malformed(message),
            CodecError::NotImplemented(message) => Self::NotImplemented(message),
            other => Self::Malformed(other.to_string()),
        }
    }
}

impl From<ReadFailure> for CodecError {
    fn from(failure: ReadFailure) -> Self {
        match failure {
            ReadFailure::Resource(limit) => Self::ResourceLimit(limit),
            ReadFailure::Malformed(message) => Self::Malformed(message),
            ReadFailure::NotImplemented(message) => Self::NotImplemented(message),
        }
    }
}

/// What a write reads of its kept source at most once: the value, or the
/// failure, which each later use meets again.
#[derive(Debug)]
pub struct ReadOnce<T>(OnceCell<Result<T, ReadFailure>>);

impl<T> Default for ReadOnce<T> {
    fn default() -> Self {
        Self(OnceCell::new())
    }
}

impl<T> ReadOnce<T> {
    /// The value that the first call read with `read`.
    ///
    /// # Errors
    ///
    /// Returns the failure of the first call.
    pub fn get_or_read(
        &self,
        read: impl FnOnce() -> Result<T, CodecError>,
    ) -> Result<&T, CodecError> {
        self.0
            .get_or_init(|| read().map_err(Into::into))
            .as_ref()
            .map_err(|failure| failure.clone().into())
    }
}

/// `decoded` as the public decode of `format` returns it, without the digests
/// that only a sidecar holds. A writer compares its document with it.
///
/// # Errors
///
/// Returns the refusal of the decode as a [`CodecError`].
pub fn admitted(
    ctx: &DecodeContext<'_>,
    decoded: Decoded,
    format: FormatId,
) -> Result<DecodeResult, CodecError> {
    DecodeResult::from_decoded_without_digests(ctx, decoded, format, &Strictness::default())
        .map_err(|failure| match failure {
            DecodeFailure::Codec(error) => error,
            refused => CodecError::malformed(refused),
        })
}

/// Reads `written`, a file that a write made, with `read`, in a session of its
/// own under `limits`. The file is no input of the caller, so its size alone
/// is no refusal.
///
/// # Errors
///
/// Returns the error of `read`, and [`CodecError::ResourceLimit`] where a
/// ceiling refused a charge, also where `read` went on after it.
pub fn read_back<T>(
    written: &[u8],
    mut limits: ResourceLimits,
    read: impl for<'a> FnOnce(&DecodeContext<'a>, View<'a>) -> Result<T, CodecError>,
) -> Result<T, CodecError> {
    limits.max_input_bytes = limits.max_input_bytes.max(u64_from_index(written.len()));
    let arena = DecodeArena::new();
    let (ctx, root) = DecodeContext::from_root_bytes(written, &arena, &DecodePolicy { limits })?;
    let result = read(&ctx, root);
    ctx.finish_session()?;
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::codec::write::{ArenaCoverage, NativeDispositions, WritePath};
    use crate::document::CadIr;
    use crate::hash::digest::Sha256Digest;
    use crate::report::export::{CensusBasis, EntityCensus};
    use crate::source_fidelity::SourceFidelity;
    use cadmpeg_core::decode::{ResourceDimension, ResourceFailure};

    #[test]
    fn a_source_is_read_once_and_a_failure_is_kept() {
        let calls = std::cell::Cell::new(0);
        let kept = ReadOnce::default();
        for _ in 0..2 {
            let read = kept.get_or_read(|| {
                calls.set(calls.get() + 1);
                Err::<(), _>(CodecError::malformed("no header"))
            });
            assert!(matches!(read, Err(CodecError::Malformed(why)) if why == "no header"));
        }
        assert_eq!(calls.get(), 1);
    }

    #[test]
    fn a_written_file_may_be_larger_than_an_input() {
        let limits = ResourceLimits {
            max_input_bytes: 1,
            ..ResourceLimits::default()
        };
        assert_eq!(
            read_back(b"three", limits, |_, root| Ok(root.window().len())).unwrap(),
            5
        );
    }

    #[test]
    fn a_refused_charge_that_the_reader_ignores_refuses_the_reading() {
        let limits = ResourceLimits {
            max_retained_bytes: 1,
            ..ResourceLimits::default()
        };
        let read = read_back(b"three", limits, |ctx, _| {
            drop(ctx.retain_bytes(1 << 40, "test"));
            Ok(())
        });
        assert!(matches!(read, Err(CodecError::ResourceLimit(_))));
    }

    #[test]
    fn a_patch_that_leaves_edits_out_is_written_only_where_no_new_file_is() {
        let body = |bytes: &[u8], write_path| {
            ExportBody::new(
                bytes.to_vec(),
                EntityCensus {
                    basis: CensusBasis::IrArenas,
                    counts: CadIr::empty().census(),
                },
                write_path,
                ArenaCoverage::Complete,
                NativeDispositions::written(),
            )
        };
        let patched = || Ok(body(b"patched", WritePath::VerbatimReplay));
        let written = |new: Result<ExportBody, CodecError>| {
            new_or_patched("no fillet".to_owned(), |_| new, patched)
        };

        let new = new_or_patched(
            "no fillet".to_owned(),
            |consumption| Ok(body(b"new", WritePath::Synthesized { consumption })),
            patched,
        )
        .unwrap();
        assert_eq!(new.bytes, b"new");
        assert!(new.notes.is_empty());
        assert!(matches!(
            new.write_path,
            WritePath::Synthesized {
                consumption: Consumption::Degraded { reason }
            } if reason == "no fillet"
        ));

        let kept = written(Err(CodecError::malformed("no round"))).unwrap();
        assert_eq!(kept.bytes, b"patched");
        assert!(
            matches!(&kept.notes[..], [note] if note.contains("no round")),
            "{:?}",
            kept.notes
        );

        let limit = ResourceLimit::new(
            ResourceDimension::RetainedBytes,
            ResourceFailure::AllocationFailed,
            1,
            1,
            1,
            "test",
        );
        assert!(matches!(
            written(Err(CodecError::ResourceLimit(limit))),
            Err(CodecError::ResourceLimit(_))
        ));
    }

    #[test]
    fn a_fidelity_without_the_record_keeps_no_source() {
        let ir = CadIr::empty();
        let fidelity = SourceFidelity::new(Sha256Digest::digest(b"source"));
        for fidelity in [None, Some(&fidelity)] {
            assert_eq!(
                EncodeInput::new(&ir, fidelity).kept_image("test:file:image#0"),
                None
            );
        }
    }
}
