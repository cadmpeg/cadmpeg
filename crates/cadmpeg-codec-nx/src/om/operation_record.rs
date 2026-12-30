// SPDX-License-Identifier: Apache-2.0
//! Bounded operation records and their distinct payload and body scan inputs.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use super::OperationLabel;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct OperationRecord<'a> {
    bytes: &'a [u8],
    label: OperationLabel<'a>,
    payload_start: usize,
    payload_offset: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct OperationPayload<'a> {
    payload: &'a [u8],
    payload_offset: usize,
    name: &'a str,
}

impl<'a> OperationPayload<'a> {
    #[cfg(test)]
    pub(crate) fn new(payload: &'a [u8], payload_offset: usize, name: &'a str) -> Option<Self> {
        payload_offset.checked_add(payload.len())?;
        Some(Self {
            payload,
            payload_offset,
            name,
        })
    }

    pub(super) fn payload(self) -> &'a [u8] {
        self.payload
    }
    pub(super) fn payload_offset(self) -> usize {
        self.payload_offset
    }
    pub(crate) fn name(self) -> &'a str {
        self.name
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct OperationBodyInput<'a> {
    bytes: &'a [u8],
    offset: usize,
    payload_start: usize,
    payload_offset: usize,
    name: &'a str,
}

impl<'a> OperationBodyInput<'a> {
    #[cfg(test)]
    pub(super) fn new(
        bytes: &'a [u8],
        offset: usize,
        payload_start: usize,
        name: &'a str,
    ) -> Option<Self> {
        bytes.get(payload_start..)?;
        offset.checked_add(bytes.len())?;
        let payload_offset = offset.checked_add(payload_start)?;
        Some(Self {
            bytes,
            offset,
            payload_start,
            payload_offset,
            name,
        })
    }

    pub(super) fn bytes(self) -> &'a [u8] {
        self.bytes
    }
    pub(super) fn offset(self) -> usize {
        self.offset
    }
    pub(super) fn payload_start(self) -> usize {
        self.payload_start
    }
    pub(super) fn payload(self) -> &'a [u8] {
        &self.bytes[self.payload_start..]
    }
    pub(super) fn payload_offset(self) -> usize {
        self.payload_offset
    }
    pub(super) fn name(self) -> &'a str {
        self.name
    }
    pub(super) fn payload_view(self) -> OperationPayload<'a> {
        OperationPayload {
            payload: self.payload(),
            payload_offset: self.payload_offset(),
            name: self.name,
        }
    }
}

impl<'a> OperationRecord<'a> {
    pub(super) fn new(bytes: &'a [u8], label: OperationLabel<'a>) -> Option<Self> {
        let label_start = usize::from(label.header.byte_len());
        let length_at = label_start.checked_add(1_usize)?;
        let expected_len = label.value.len().checked_add(2_usize)?;
        let text_start = label_start.checked_add(2_usize)?;
        let label_end = text_start.checked_add(label.value.len())?;
        let payload_start = label_end.checked_add(1_usize)?;
        if bytes.get(label_start) != Some(&0x03)
            || usize::from(*bytes.get(length_at)?) != expected_len
            || bytes.get(text_start..label_end)? != label.value.as_bytes()
            || bytes.get(label_end) != Some(&0)
        {
            return None;
        }
        label.header.offset().checked_add(bytes.len())?;
        let payload_offset = label.header.offset().checked_add(payload_start)?;
        Some(Self {
            bytes,
            label,
            payload_start,
            payload_offset,
        })
    }

    pub(crate) fn bound_payload(self, len: usize) -> Option<Self> {
        Some(Self {
            bytes: self.bytes.get(..self.payload_start.checked_add(len)?)?,
            label: self.label,
            payload_start: self.payload_start,
            payload_offset: self.payload_offset,
        })
    }
    pub(crate) fn label(self) -> OperationLabel<'a> {
        self.label
    }
    pub(crate) fn bytes(self) -> &'a [u8] {
        self.bytes
    }
    pub(crate) fn offset(self) -> usize {
        self.label.header.offset()
    }
    pub(crate) fn payload(self) -> &'a [u8] {
        &self.bytes[self.payload_start..]
    }
    pub(crate) fn payload_offset(self) -> usize {
        self.payload_offset
    }
    pub(crate) fn body_view(self) -> OperationBodyInput<'a> {
        OperationBodyInput {
            bytes: self.bytes,
            offset: self.offset(),
            payload_start: self.payload_start,
            payload_offset: self.payload_offset,
            name: self.label.value,
        }
    }
    pub(crate) fn payload_view(self) -> OperationPayload<'a> {
        self.body_view().payload_view()
    }
}

#[cfg(test)]
mod tests {

    use super::OperationBodyInput;

    #[test]
    fn body_scan_preserves_prefix_references_and_excludes_payload_body_writes() {
        let bytes = b"\x01\x02\x10\x42\xff\x00\x01\x02\x0b\x21\x97\x75\x01\x02\x10\x22\xff";
        let body = OperationBodyInput::new(bytes, 100, 6, "EXTRUDE").unwrap();
        let references = crate::om::operation_body_references(body);
        assert_eq!(references.len(), 1);
        assert_eq!(references[0].offset, 103);
        assert_eq!(references[0].object_index.value(), 0x42);
        assert_eq!(body.payload(), &bytes[6..]);
        assert_eq!(body.payload_offset(), 106);
        assert!(OperationBodyInput::new(bytes, 100, bytes.len() + 1, "EXTRUDE").is_none());
        assert!(
            OperationBodyInput::new(bytes, usize::MAX - bytes.len(), bytes.len(), "EXTRUDE")
                .is_some()
        );
        assert!(
            OperationBodyInput::new(bytes, usize::MAX - bytes.len() + 1, 0, "EXTRUDE").is_none()
        );
    }
}
