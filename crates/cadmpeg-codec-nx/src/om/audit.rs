// SPDX-License-Identifier: Apache-2.0
//! Audit fields determine the complete framed row and its byte length.

use super::{state_index::StateIndexToken, state_tagged_value::StateTaggedValue};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct AuditRecord {
    pub(crate) ordinal: StateIndexToken,
    pub(crate) frame_selector: Option<u8>,
    pub(crate) timestamp: u32,
    pub(crate) value: StateTaggedValue,
}

impl AuditRecord {
    pub(crate) fn byte_len(self) -> usize {
        7 + self.ordinal.raw().len() + self.value.raw().len() + self.frame_selector.map_or(0, |_| 4)
    }

    pub(crate) fn raw(self) -> Vec<u8> {
        let (bytes, len) = self.raw_array();
        bytes[..len].to_vec()
    }

    /// The complete frame fits in 19 bytes; serializers use this stack value.
    pub(crate) fn raw_array(self) -> ([u8; 19], usize) {
        let mut bytes = [0_u8; 19];
        let mut at = 0;
        bytes[at] = 0x04;
        at += 1;
        let ordinal = self.ordinal.raw();
        bytes[at..at + ordinal.len()].copy_from_slice(ordinal);
        at += ordinal.len();
        bytes[at] = 0x13;
        at += 1;
        if let Some(selector) = self.frame_selector {
            bytes[at..at + 4].copy_from_slice(&[0x04, 0x05, selector, 0x00]);
            at += 4;
        }
        bytes[at] = 0xe0;
        at += 1;
        bytes[at..at + 4].copy_from_slice(&self.timestamp.to_be_bytes());
        at += 4;
        let value = self.value.raw();
        bytes[at..at + value.len()].copy_from_slice(value);
        at += value.len();
        (bytes, at)
    }
}

/// Source positions are derived from the immutable fields and a checked origin.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct AuditTrailRow {
    record: AuditRecord,
    base: usize,
    at: usize,
}

impl AuditTrailRow {
    pub(super) fn new(base: usize, at: usize, record: AuditRecord) -> Option<Self> {
        base.checked_add(at.checked_add(record.byte_len())?)?;
        Some(Self { record, base, at })
    }

    pub(crate) fn record(self) -> AuditRecord {
        self.record
    }
    pub(crate) fn offset(self) -> usize {
        self.base + self.at
    }
    pub(super) fn local_end(self) -> usize {
        self.at + self.record.byte_len()
    }
}
