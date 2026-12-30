// SPDX-License-Identifier: Apache-2.0
//! Audit fields determine the complete framed row and its byte length.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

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
        [
            7_usize,
            self.ordinal.raw().len(),
            self.value.raw().len(),
            self.frame_selector.map_or(0, |_| 4),
        ]
        .into_iter()
        .sum()
    }

    pub(crate) fn raw(self) -> Vec<u8> {
        let (bytes, len) = self.raw_array();
        bytes[..len].to_vec()
    }

    pub(crate) fn raw_array(self) -> ([u8; 20], usize) {
        let mut bytes = [0_u8; 20];
        let mut at = 0_usize;
        let mut push = |part: &[u8]| {
            if let Some((end, dst)) = at
                .checked_add(part.len())
                .and_then(|end| Some((end, bytes.get_mut(at..end)?)))
            {
                dst.copy_from_slice(part);
                at = end;
            }
        };
        push(&[0x04]);
        push(self.ordinal.raw());
        push(&[0x13]);
        if let Some(selector) = self.frame_selector {
            push(&[0x04, 0x05, selector, 0x00]);
        }
        push(&[0xe0]);
        push(&self.timestamp.to_be_bytes());
        push(self.value.raw());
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
    use crate::om::state_index::StateIndexToken;
    use crate::om::state_tagged_value::StateTaggedValue;

    #[test]
    fn raw_array_supports_maximum_20_byte_audit_record() {
        let ordinal = StateIndexToken::read_at(&[0xc0, 0x01, 0x02, 0x03], 0).unwrap();
        let value = StateTaggedValue::read_at(&[0xe0, 0x04, 0x05, 0x06, 0x07], 0).unwrap();
        let record = AuditRecord {
            ordinal,
            frame_selector: Some(0x09),
            timestamp: 0x0a0b_0c0d,
            value,
        };
        assert_eq!(record.byte_len(), 20);
        let (bytes, len) = record.raw_array();
        assert_eq!(len, 20);
        assert_eq!(
            &bytes[..len],
            &[
                0x04, 0xc0, 0x01, 0x02, 0x03, 0x13, 0x04, 0x05, 0x09, 0x00, 0xe0, 0x0a, 0x0b, 0x0c,
                0x0d, 0xe0, 0x04, 0x05, 0x06, 0x07,
            ]
        );
        assert_eq!(record.raw(), bytes);
        assert!(AuditTrailRow::new(usize::MAX - 19, 0, record).is_none());
        let row = AuditTrailRow::new(usize::MAX - 20, 0, record).unwrap();
        assert_eq!(row.offset(), usize::MAX - 20);
        assert_eq!(row.local_end(), 20);
    }
}
