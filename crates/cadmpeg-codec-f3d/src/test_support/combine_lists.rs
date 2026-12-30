// SPDX-License-Identifier: Apache-2.0
//! A `Combine` scope in the operand-list prologue, with its operand records.

use super::{indexed_header, lp_utf16, push_marked_reference};
use cadmpeg_test_support::bytes::push_lp;

pub(crate) const SCOPE: u32 = 400;
pub(crate) const TARGET: u32 = 411;
const TARGET_OPERATION: u32 = 410;
const IDENTITY: u64 = 77;
const ZERO_GUID: &str = "00000000-0000-0000-0000-000000000000";

pub(crate) struct CombineLists {
    pub(crate) class_tag: [u8; 3],
    pub(crate) paired_class_tag: [u8; 3],
    pub(crate) operation: u32,
    /// The selection record of each tool. The record before it is the
    /// operation-identity record of the tool.
    pub(crate) tools: &'static [u32],
    pub(crate) property_block: bool,
    /// The empty list before the created-body list.
    pub(crate) leading_list: bool,
    pub(crate) keep_tools: bool,
    /// The record that the operation entry references.
    pub(crate) entry: Option<u32>,
    pub(crate) created: &'static [u32],
    /// Bytes between the operand lists and the reference table.
    pub(crate) gap: usize,
    pub(crate) tail: usize,
}

fn push_list(bytes: &mut Vec<u8>, records: &[u32]) {
    bytes.extend_from_slice(&u32::try_from(records.len()).unwrap().to_le_bytes());
    for record in records {
        push_marked_reference(bytes, *record);
    }
}

fn push_operand(bytes: &mut Vec<u8>, selection: u32, identity: Option<u64>) {
    let operation = selection - 1;
    indexed_header(bytes, *b"326", operation);
    bytes.extend_from_slice(&[0; 9]);
    bytes.push(u8::from(identity.is_some()));
    if let Some(identity) = identity {
        bytes.extend_from_slice(&1_u32.to_le_bytes());
        push_lp(bytes, "DcFeatureOperationIdFlag");
        push_lp(bytes, "IntrinsicMetaTypeuint64");
        bytes.extend_from_slice(&identity.to_le_bytes());
    }
    push_list(bytes, &[selection]);
    indexed_header(bytes, *b"262", operation);
    indexed_header(bytes, *b"299", selection);
    lp_utf16(bytes, "11111111-2222-4333-8444-555555555555");
    lp_utf16(bytes, "66666666-7777-4888-8999-aaaaaaaaaaaa");
    indexed_header(bytes, *b"262", selection);
}

impl CombineLists {
    pub(crate) fn bytes(&self) -> Vec<u8> {
        let operations = self.tools.iter().map(|tool| tool - 1).collect::<Vec<_>>();
        let nodes = self
            .tools
            .iter()
            .filter(|_| !self.keep_tools)
            .map(|tool| tool + 100)
            .collect::<Vec<_>>();
        let mut bytes = Vec::new();
        indexed_header(&mut bytes, self.class_tag, SCOPE);
        bytes.extend_from_slice(&[0; 9]);
        bytes.push(u8::from(self.property_block));
        if self.property_block {
            bytes.extend_from_slice(&[0; 4]);
        }
        bytes.extend_from_slice(&self.operation.to_le_bytes());
        push_list(&mut bytes, &[]);
        bytes.extend_from_slice(&[u8::from(self.keep_tools), 0]);
        bytes.extend_from_slice(&1_u32.to_le_bytes());
        match self.entry {
            Some(record) => push_marked_reference(&mut bytes, record),
            None => bytes.push(0),
        }
        bytes.extend_from_slice(&IDENTITY.to_le_bytes());
        push_list(&mut bytes, &operations);
        if self.leading_list {
            push_list(&mut bytes, &[]);
        }
        push_list(&mut bytes, self.created);
        push_list(&mut bytes, &nodes);
        push_list(&mut bytes, &[TARGET_OPERATION]);
        lp_utf16(&mut bytes, ZERO_GUID);
        bytes.extend_from_slice(&[0; 3]);
        bytes.resize(bytes.len() + self.gap, 0);
        let table = self
            .tools
            .iter()
            .chain([&TARGET])
            .flat_map(|selection| [selection - 1, *selection])
            .collect::<Vec<_>>();
        push_list(&mut bytes, &table);
        bytes.extend_from_slice(&17_u32.to_le_bytes());
        lp_utf16(&mut bytes, "Combine");
        let tail = bytes.len();
        bytes.resize(tail + self.tail, 0);
        bytes[tail..tail + 4].copy_from_slice(&2_u32.to_le_bytes());
        bytes[tail + 31..tail + 35].copy_from_slice(&16_u32.to_le_bytes());
        indexed_header(&mut bytes, self.paired_class_tag, SCOPE);
        for tool in self.tools {
            push_operand(&mut bytes, *tool, Some(IDENTITY));
        }
        push_operand(&mut bytes, TARGET, None);
        bytes
    }
}

/// Operand lists whose frame has the length of an extended-reference frame.
pub(crate) const EXTENDED_LENGTH: CombineLists = CombineLists {
    class_tag: *b"329",
    paired_class_tag: *b"261",
    operation: 0,
    tools: &[421, 431],
    property_block: false,
    leading_list: false,
    keep_tools: false,
    entry: None,
    created: &[],
    gap: 0,
    tail: 77,
};

/// Operand lists whose frame has the length of a compact frame.
pub(crate) const COMPACT_LENGTH: CombineLists = CombineLists {
    class_tag: *b"387",
    paired_class_tag: *b"261",
    operation: 1,
    tools: &[421],
    property_block: true,
    leading_list: true,
    keep_tools: false,
    entry: None,
    created: &[],
    gap: 0,
    tail: 78,
};

/// Operand lists that also store every fixed field of a compact frame.
pub(crate) const COMPACT_FIELDS: CombineLists = CombineLists {
    property_block: false,
    leading_list: false,
    keep_tools: true,
    entry: Some(440),
    tail: 87,
    ..COMPACT_LENGTH
};

/// Operand lists that also store every fixed field of an extended-reference
/// frame.
pub(crate) const EXTENDED_FIELDS: CombineLists = CombineLists {
    keep_tools: true,
    entry: Some(440),
    created: &[450],
    tail: 78,
    ..EXTENDED_LENGTH
};
