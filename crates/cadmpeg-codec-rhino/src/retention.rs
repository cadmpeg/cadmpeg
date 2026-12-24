// SPDX-License-Identifier: Apache-2.0
//! The source bytes a decode keeps beside the model.

use std::ops::Range;

use cadmpeg_core::decode::{u64_from_index, DecodeContext};
use cadmpeg_core::CodecError;
use cadmpeg_ir::hash::sha256_hex;
use cadmpeg_ir::ids::UnknownId;
use cadmpeg_ir::unknown::UnknownRecord;

/// Maximum bytes retained for one Rhino source record.
pub(crate) const RECORD_CAP: usize = 16 * 1024 * 1024;
/// Maximum bytes retained across all Rhino source records of one document.
pub(crate) const DOCUMENT_CAP: usize = 256 * 1024 * 1024;

/// The bytes the source records of one document keep, within the codec's caps.
pub(crate) struct SourceRetention {
    record_cap: usize,
    document_cap: usize,
    kept: usize,
}

impl SourceRetention {
    pub(crate) const fn new() -> Self {
        Self::within(RECORD_CAP, DOCUMENT_CAP)
    }

    pub(crate) const fn within(record_cap: usize, document_cap: usize) -> Self {
        Self {
            record_cap,
            document_cap,
            kept: 0,
        }
    }

    /// The record `id` of the bytes of `data` at `range`: the bytes where the
    /// caps leave room for them, and their length and digest otherwise.
    ///
    /// # Errors
    ///
    /// A refusal of the session's retained-byte limit, under `operation`.
    pub(crate) fn record(
        &mut self,
        ctx: &DecodeContext<'_>,
        id: UnknownId,
        data: &[u8],
        range: Range<usize>,
        operation: &'static str,
    ) -> Result<UnknownRecord, CodecError> {
        let offset = u64_from_index(range.start);
        let bytes = &data[range];
        let length = u64_from_index(bytes.len());
        let kept = self
            .kept
            .checked_add(bytes.len())
            .filter(|kept| bytes.len() <= self.record_cap && *kept <= self.document_cap);
        let Some(kept) = kept else {
            return Ok(UnknownRecord::unavailable(
                id,
                offset,
                length,
                sha256_hex(bytes),
                Vec::new(),
            ));
        };
        ctx.retain_bytes(length, operation)?;
        self.kept = kept;
        Ok(UnknownRecord::retained(
            id,
            offset,
            bytes.to_vec(),
            Vec::new(),
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_record_past_either_cap_keeps_its_length_and_digest() {
        let ctx = cadmpeg_core::decode::test_support::service_decode_context();
        let mut retention = SourceRetention::within(4, 6);
        let mut kept = |ordinal: u64, range: Range<usize>| {
            let id = UnknownId::compose(
                &cadmpeg_ir::identity_namespace!("rhino", "test", "record"),
                ordinal,
            );
            retention
                .record(&ctx, id, b"0123456789", range, "test record")
                .expect("record")
                .data()
                .is_some()
        };
        assert!(kept(0, 0..4));
        assert!(!kept(1, 0..5));
        assert!(!kept(2, 4..7));
        assert!(kept(3, 4..6));
        assert!(!kept(4, 6..7));
    }
}
