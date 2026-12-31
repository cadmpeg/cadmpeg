// SPDX-License-Identifier: Apache-2.0
//! The rows of an audit trail, one for each save (`siemens_nx.md` §3.4).
//! Their fields determine the complete framed row and its byte length.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use super::{
    state_index::{NumberToken, ShortToken},
    state_tagged_value::StateTaggedValue,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct AuditRecord {
    /// The place of the user in the shared list, where the row is the first one
    /// of a chain of entries.
    pub(crate) frame_selector: Option<u8>,
    pub(crate) timestamp: u32,
    pub(crate) value: StateTaggedValue,
    pub(crate) last_object_id: NumberToken,
    pub(crate) save: ShortToken,
    /// The last field of the entry, of 16 bits. Its meaning is not known.
    pub(crate) closing_number: ShortToken,
}

impl AuditRecord {
    pub(crate) fn byte_len(self) -> usize {
        [
            5_usize,
            self.value.raw().len(),
            self.last_object_id.raw().len(),
            self.save.raw().len(),
            self.closing_number.raw().len(),
            self.frame_selector.map_or(0, |_| 4),
        ]
        .into_iter()
        .sum()
    }

    pub(crate) fn raw(self) -> Vec<u8> {
        let (bytes, len) = self.raw_array();
        bytes[..len].to_vec()
    }

    pub(crate) fn raw_array(self) -> ([u8; 24], usize) {
        let mut bytes = [0_u8; 24];
        let mut at = 0_usize;
        let mut push = |part: &[u8]| {
            if cadmpeg_core::bytes::overwrite(&mut bytes, at, part).is_ok() {
                if let Some(end) = at.checked_add(part.len()) {
                    at = end;
                }
            }
        };
        if let Some(selector) = self.frame_selector {
            push(&[0x04, 0x05, selector, 0x00]);
        }
        push(&[0xe0]);
        push(&self.timestamp.to_be_bytes());
        push(self.value.raw());
        push(self.last_object_id.raw());
        push(self.save.raw());
        push(self.closing_number.raw());
        (bytes, at)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct AuditTrailRow {
    record: AuditRecord,
    offset: usize,
    local_end: usize,
}

impl AuditTrailRow {
    pub(super) fn new(base: usize, at: usize, record: AuditRecord) -> Option<Self> {
        let local_end = at.checked_add(record.byte_len())?;
        base.checked_add(local_end)?;
        let offset = base.checked_add(at)?;
        Some(Self {
            record,
            offset,
            local_end,
        })
    }

    pub(crate) fn record(self) -> AuditRecord {
        self.record
    }
    pub(crate) fn offset(self) -> usize {
        self.offset
    }
    pub(super) fn local_end(self) -> usize {
        self.local_end
    }
}

#[cfg(test)]
mod tests {
    use super::{AuditRecord, AuditTrailRow};
    use crate::om::state_index::{NumberToken, ShortToken};
    use crate::om::state_tagged_value::StateTaggedValue;

    #[test]
    fn raw_array_supports_maximum_24_byte_audit_record() {
        let record = AuditRecord {
            frame_selector: Some(0x09),
            timestamp: 0x0a0b_0c0d,
            value: StateTaggedValue::read_at(&[0xe0, 0x04, 0x05, 0x06, 0x07], 0).unwrap(),
            last_object_id: NumberToken::read_at(&[0xc0, 0x11, 0x12, 0x13], 0).unwrap(),
            save: ShortToken::read_at(&[0xc0, 0x11, 0x22], 0).unwrap(),
            closing_number: ShortToken::read_at(&[0xc0, 0x21, 0x22], 0).unwrap(),
        };
        assert_eq!(record.byte_len(), 24);
        let (bytes, len) = record.raw_array();
        assert_eq!(len, 24);
        assert_eq!(
            &bytes[..len],
            &[
                0x04, 0x05, 0x09, 0x00, 0xe0, 0x0a, 0x0b, 0x0c, 0x0d, 0xe0, 0x04, 0x05, 0x06, 0x07,
                0xc0, 0x11, 0x12, 0x13, 0xc0, 0x11, 0x22, 0xc0, 0x21, 0x22,
            ]
        );
        assert_eq!(record.raw(), bytes);
        assert!(AuditTrailRow::new(usize::MAX - 23, 0, record).is_none());
        let row = AuditTrailRow::new(usize::MAX - 24, 0, record).unwrap();
        assert_eq!(row.offset(), usize::MAX - 24);
        assert_eq!(row.local_end(), 24);
    }
}
