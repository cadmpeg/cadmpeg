// SPDX-License-Identifier: Apache-2.0
//! Registry dispatch for bounded feature-only scans.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::io::{Cursor, Read, Seek, SeekFrom};

use cadmpeg_core::decode::ResourceDimension;
use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodeDepth, DecodePolicy, View};
use cadmpeg_core::scan::{DesignScan, ScanBudget, ScanClock, ScanLimits, ScanReader, StopReason};
use cadmpeg_core::CodecError;

use crate::catalog::{ResolveSourceError, ResolvedSource};
use crate::{InputCatalog, DETECTION_PREFIX_LEN};

/// Detects and scans a native feature listing under one shared budget.
pub fn scan_design(input: View<'_>, limits: ScanLimits, cancel: &dyn ScanClock) -> DesignScan {
    InputCatalog::with_builtins().scan_design(input, limits, cancel)
}

/// Scans one named reader and skips content detection.
///
/// A descriptor with no feature scan returns [`StopReason::Unsupported`] and
/// an unstarted census.
pub fn scan_design_as(
    input: View<'_>,
    limits: ScanLimits,
    cancel: &dyn ScanClock,
    forced: &crate::NativeDescriptor,
) -> DesignScan {
    let budget = ScanBudget::new(limits, cancel);
    if let Err(reason) = budget.check() {
        let mut scan = DesignScan::new(Some(forced.id().as_str()));
        scan.finish(&budget, Err(reason));
        return scan;
    }
    forced.scan_with_budget(input, &budget)
}

impl InputCatalog {
    /// Detects a reader and scans its listing while preserving a bounded prefix.
    #[doc(hidden)]
    pub fn scan_design(
        &self,
        input: View<'_>,
        limits: ScanLimits,
        cancel: &dyn ScanClock,
    ) -> DesignScan {
        let budget = ScanBudget::new(limits, cancel);
        let mut scan = DesignScan::new(None);
        let result = detect(self, input, &budget);
        match result {
            Ok(id) => {
                scan.format = Some(id.clone());
                if let Some(descriptor) = self
                    .descriptors()
                    .find(|descriptor| descriptor.format_id().as_str() == id)
                {
                    return descriptor.scan(input, &budget);
                }
                scan.finish(
                    &budget,
                    Err(StopReason::Unsupported(format!(
                        "reader {id} is absent from this build"
                    ))),
                );
            }
            Err(reason) => scan.finish(&budget, Err(reason)),
        }
        scan
    }
}

/// Names the format of `input` with the resolution that loading and inspection
/// use, so a scan and a load agree. Its reads, expansions and storage come out
/// of `budget`.
fn detect(
    catalog: &InputCatalog,
    input: View<'_>,
    budget: &ScanBudget<'_>,
) -> Result<String, StopReason> {
    budget.check()?;
    let length = input.window().len().min(DETECTION_PREFIX_LEN);
    let prefix = ScanReader::source(input, budget).take(length)?;
    let limits = budget.limits();
    let arena = DecodeArena::new();
    let mut policy = DecodePolicy::default();
    policy.limits.max_retained_bytes = limits.retained_bytes;
    policy.limits.max_decompressed_bytes_total = limits.expanded_bytes;
    policy.limits.max_decompressed_bytes_per_expand = limits.expanded_bytes;
    let ctx = DecodeContext::new(&arena, &policy, DecodeDepth::Container);
    let mut source = MeteredSource {
        bytes: Cursor::new(input.window()),
        budget,
    };
    let resolved = catalog.resolve_seekable_source(&ctx, prefix, &mut source, None);
    // A detector can answer past a refused read; the refusal stands.
    if let Some(reason) = budget.stop_reason() {
        return Err(reason);
    }
    budget.check()?;
    match resolved {
        Ok(ResolvedSource::Native { codec, .. }) => Ok(codec.id().as_str().to_owned()),
        Ok(ResolvedSource::Cadir) => Ok(crate::Format::Cadir.name().as_str().to_owned()),
        Ok(ResolvedSource::Unrecognized) | Err(ResolveSourceError::Ambiguous(_)) => {
            Err(StopReason::Unrecognized)
        }
        Err(ResolveSourceError::Codec(CodecError::ResourceLimit(limit))) => {
            Err(if limit.dimension == ResourceDimension::DecompressedBytes {
                StopReason::ExpandedBytes
            } else {
                StopReason::RetainedBytes
            })
        }
        Err(error) => Err(StopReason::Malformed(error.to_string())),
    }
}

/// The input as a source whose reads are charged to a scan.
struct MeteredSource<'a, 'b> {
    bytes: Cursor<&'a [u8]>,
    budget: &'b ScanBudget<'b>,
}

impl Read for MeteredSource<'_, '_> {
    fn read(&mut self, buffer: &mut [u8]) -> std::io::Result<usize> {
        let count = self.bytes.read(buffer)?;
        self.budget
            .source(cadmpeg_core::decode::u64_from_index(count))
            .map_err(std::io::Error::other)?;
        Ok(count)
    }
}

impl Seek for MeteredSource<'_, '_> {
    fn seek(&mut self, position: SeekFrom) -> std::io::Result<u64> {
        self.bytes.seek(position)
    }
}
