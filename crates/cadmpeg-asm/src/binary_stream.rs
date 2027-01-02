// SPDX-License-Identifier: Apache-2.0
//! The framing of a binary model stream: its header, the start of its records,
//! and the boundary of its construction history.
#![cfg_attr(
    not(test),
    deny(
        clippy::arithmetic_side_effects,
        clippy::disallowed_methods,
        clippy::indexing_slicing
    )
)]

use crate::kernel_header::{read_string_region, BinaryHeader, KernelFamily, RefWidth};

impl BinaryHeader {
    /// Parse the header of a binary stream of either family. `None` when the
    /// bytes start with no binary kernel magic.
    #[must_use]
    pub fn parse(bytes: &[u8]) -> Option<Self> {
        crate::asm_header::parse(bytes).or_else(|| crate::acis_header::parse(bytes))
    }

    /// Byte offset of the first record in `bytes`, the stream this header was
    /// parsed from. `None` when the three product strings and the three
    /// tolerance doubles do not frame.
    #[must_use]
    pub fn record_stream_start(&self, bytes: &[u8]) -> Option<usize> {
        let strings_at = match (self.family, self.width) {
            (KernelFamily::Acis, _) => crate::layout::acisheader_binaryfile4::LEN,
            (KernelFamily::Asm, RefWidth::Four) => crate::layout::asmheader_binaryfile4::LEN,
            (KernelFamily::Asm, RefWidth::Eight) => crate::layout::asmheader_binaryfile8::LEN,
        };
        let region = read_string_region(bytes, strings_at);
        if region.strings.contains(&None) || region.doubles.contains(&None) {
            return None;
        }
        let position = region.end;
        Some(if self.metadata.has_extended_records() {
            crate::acis_header::skip_key(bytes, position)
        } else {
            position
        })
    }

    /// Byte offset of the construction history in `bytes`, the stream this
    /// header was parsed from. `None` when the header declares no history
    /// partition or the records before it do not lex.
    #[must_use]
    pub fn solved_record_limit(&self, bytes: &[u8]) -> Option<usize> {
        if !self.metadata.has_history_partition() {
            return None;
        }
        let start = self.record_stream_start(bytes)?;
        crate::sab::scan_history_boundary(
            bytes,
            start,
            self.width,
            self.metadata.has_extended_records(),
        )
    }
}
