// SPDX-License-Identifier: Apache-2.0
//! `Brep Data` kernel record tree.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]
#![cfg_attr(not(test), deny(clippy::disallowed_methods))]
#![cfg_attr(not(test), deny(clippy::indexing_slicing))]

use std::ops::Range;

use cadmpeg_core::decode::{u64_from_index, ParseError, View};
use cadmpeg_core::CodecError;

use crate::layout::{kernel_record_header as record, token, tree_node_header as node};

#[derive(Debug)]
pub(crate) struct TreeError(CodecError);

impl From<ParseError> for TreeError {
    fn from(error: ParseError) -> Self {
        Self(error.into())
    }
}

impl From<TreeError> for CodecError {
    fn from(error: TreeError) -> Self {
        error.0
    }
}

fn malformed(message: impl Into<String>) -> TreeError {
    TreeError(CodecError::Malformed(message.into()))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Kernel {
    Acis,
    Parasolid,
    Other(u32),
}

impl Kernel {
    fn from_tag(tag: u32) -> Self {
        match tag {
            token::KERNEL_ACIS => Self::Acis,
            token::KERNEL_PARASOLID => Self::Parasolid,
            other => Self::Other(other),
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct KernelRecord<'a> {
    pub(crate) kernel: Kernel,
    pub(crate) follows_node: bool,
    /// The low byte of `marker` is `0x01`, and the header words at `words`
    /// and `reserved` equal `1, 1, 1, 0`.
    pub(crate) canonical_header: bool,
    pub(crate) assembly: Option<usize>,
    pub(crate) end: usize,
    pub(crate) child_start: Option<usize>,
    pub(crate) bytes: View<'a>,
}

#[derive(Debug)]
pub(crate) struct Tree<'a> {
    pub(crate) records: Vec<KernelRecord<'a>>,
    pub(crate) assemblies: Vec<Assembly>,
    /// Why each record that is given up does not read.
    pub(crate) unread: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Assembly {
    pub(crate) parent: Option<usize>,
    pub(crate) end: usize,
}

struct Node {
    start: usize,
    end: usize,
    parent: Option<usize>,
    holds_pair: bool,
}

struct Level {
    start: usize,
    end: usize,
    node: Option<usize>,
    holds_record: bool,
    after_node: Option<usize>,
}

impl Level {
    const fn new(start: usize, end: usize, node: Option<usize>) -> Self {
        Self {
            start,
            end,
            node,
            holds_record: false,
            after_node: None,
        }
    }
}

pub(crate) fn read(payload: View<'_>) -> Result<Tree<'_>, TreeError> {
    let mut cursor = payload;
    let mut levels = vec![Level::new(payload.start(), payload.end(), None)];
    let mut records = Vec::new();
    let mut nodes: Vec<Node> = Vec::new();
    let mut closed_nodes = Vec::new();
    let mut child_nodes = Vec::new();
    let mut unread = Vec::new();
    loop {
        while levels
            .last()
            .is_some_and(|level| level.end == cursor.position())
        {
            let Some(closed) = levels.pop() else {
                break;
            };
            closed_nodes.extend(closed.node);
            if let Some(parent) = levels.last_mut() {
                parent.holds_record |= closed.holds_record;
                parent.after_node = closed.holds_record.then_some(closed.start);
            }
        }
        let Some(end) = levels.last().map(|level| level.end) else {
            break;
        };
        let at = cursor.position();
        if View::u32_le_at(cursor.unread(), record::MARKER).is_some_and(|marker| marker != 0) {
            let length = cursor.req_u32_le()?;
            let length = cursor.counted(u64::from(length), 1).ok_or_else(|| {
                malformed(format!("kernel record length {length} exceeds the payload"))
            })?;
            cursor.req_take(length.get())?;
            if cursor.position() > end {
                return Err(malformed("kernel record crosses its node end"));
            }
            let whole = payload
                .child(at, cursor.position())
                .ok_or_else(|| malformed("kernel record escapes the payload"))?;
            // Its stated length is sound, so the walk goes on behind it.
            let mut record = match kernel_record(whole) {
                Ok(record) => record,
                Err(error) => {
                    unread.push(CodecError::from(error).to_string());
                    if let Some(level) = levels.last_mut() {
                        level.holds_record = true;
                        level.after_node = None;
                    }
                    continue;
                }
            };
            record.end = whole
                .end()
                .checked_sub(payload.start())
                .ok_or_else(|| malformed("kernel record ends before payload start"))?;
            if let Some(level) = levels.last_mut() {
                if let Some(child) = level.after_node {
                    record.follows_node = true;
                    let child_rel = child
                        .checked_sub(payload.start())
                        .ok_or_else(|| malformed("child node precedes payload start"))?;
                    record.child_start = Some(child_rel);
                    child_nodes.push(child..at);
                    if let Some(node) = level.node {
                        if let Some(slot) = nodes.get_mut(node) {
                            slot.holds_pair = true;
                        }
                        record.assembly = Some(node);
                    }
                }
                level.holds_record = true;
                level.after_node = None;
            }
            records.push(record);
        } else {
            let length = cursor.req_u64_le()?;
            let node_end = u64_from_index(at)
                .checked_add(length)
                .filter(|node_end| {
                    length >= u64_from_index(node::LEN) && *node_end <= u64_from_index(end)
                })
                .ok_or_else(|| malformed(format!("tree node length {length} is out of range")))?;
            let node_end = usize::try_from(node_end)
                .map_err(|_| malformed("tree node end does not fit memory"))?;
            let parent = levels.last_mut().and_then(|level| {
                level.after_node = None;
                level.node
            });
            let node = if levels.len() > 1 {
                let rel_end = node_end
                    .checked_sub(payload.start())
                    .ok_or_else(|| malformed("tree node ends before payload start"))?;
                let index = nodes.len();
                nodes.push(Node {
                    start: at,
                    end: rel_end,
                    parent,
                    holds_pair: false,
                });
                Some(index)
            } else {
                None
            };
            levels.push(Level::new(at, node_end, node));
        }
    }
    within_parts(&mut records, &mut nodes, child_nodes);
    Ok(Tree {
        unread,
        ..assemble(records, &mut nodes, &closed_nodes)
    })
}

fn within_parts(
    records: &mut [KernelRecord<'_>],
    nodes: &mut [Node],
    mut child_nodes: Vec<Range<usize>>,
) {
    child_nodes.sort_by_key(|span| span.start);
    let mut outer: Vec<Range<usize>> = Vec::new();
    for span in child_nodes {
        if outer.last().is_none_or(|last| span.start >= last.end) {
            outer.push(span);
        }
    }
    let inside = |at: usize| {
        let index = outer.partition_point(|span| span.start <= at);
        index
            .checked_sub(1)
            .and_then(|prev| outer.get(prev))
            .is_some_and(|span| at < span.end)
    };
    for record in records
        .iter_mut()
        .filter(|record| inside(record.bytes.start()))
    {
        record.follows_node = false;
        record.assembly = None;
        record.child_start = None;
    }
    for node in nodes.iter_mut().filter(|node| inside(node.start)) {
        node.holds_pair = false;
    }
}

fn assemble<'a>(
    mut records: Vec<KernelRecord<'a>>,
    nodes: &mut [Node],
    closed: &[usize],
) -> Tree<'a> {
    for index in 0..nodes.len() {
        let Some(node) = nodes.get(index) else {
            continue;
        };
        if node.holds_pair {
            let mut at = node.parent;
            while let Some(parent) = at {
                let Some(slot) = nodes.get_mut(parent) else {
                    break;
                };
                if slot.holds_pair {
                    break;
                }
                slot.holds_pair = true;
                at = slot.parent;
            }
        }
    }
    let mut number: Vec<Option<usize>> = nodes.iter().map(|_| None).collect();
    let mut order = Vec::new();
    for &node in closed
        .iter()
        .filter(|&&node| nodes.get(node).is_some_and(|entry| entry.holds_pair))
    {
        if let Some(slot) = number.get_mut(node) {
            *slot = Some(order.len());
        }
        order.push(node);
    }
    let holder = |mut node: Option<usize>| {
        while let Some(at) = node {
            if let Some(Some(id)) = number.get(at) {
                return Some(*id);
            }
            node = nodes.get(at).and_then(|entry| entry.parent);
        }
        None
    };
    let assemblies = order
        .iter()
        .filter_map(|&node| {
            let entry = nodes.get(node)?;
            Some(Assembly {
                parent: holder(entry.parent),
                end: entry.end,
            })
        })
        .collect();
    for record in &mut records {
        record.assembly = record
            .assembly
            .and_then(|node| number.get(node).copied().flatten());
    }
    Tree {
        records,
        assemblies,
        unread: Vec::new(),
    }
}

const MARKER_LOW_BYTE: u8 = 0x01;

fn kernel_record(whole: View<'_>) -> Result<KernelRecord<'_>, TreeError> {
    let header = whole.window();
    let at = whole.start();
    let field = |offset: usize| {
        View::u32_le_at(header, offset)
            .ok_or_else(|| malformed(format!("kernel record at {at} is shorter than its header")))
    };
    let marker = field(record::MARKER)?;
    let tag = field(record::KERNEL)?;
    let words = [
        field(record::WORDS)?,
        field(
            record::WORDS
                .checked_add(4)
                .ok_or_else(|| malformed("kernel record header offset overflows"))?,
        )?,
        field(
            record::WORDS
                .checked_add(8)
                .ok_or_else(|| malformed("kernel record header offset overflows"))?,
        )?,
        field(record::RESERVED)?,
    ];
    let body_start = at
        .checked_add(record::LEN)
        .ok_or_else(|| malformed("kernel record body offset overflows"))?;
    let bytes = whole
        .child(body_start, whole.end())
        .ok_or_else(|| malformed(format!("kernel record at {at} is shorter than its header")))?;
    Ok(KernelRecord {
        kernel: Kernel::from_tag(tag),
        follows_node: false,
        canonical_header: marker.to_le_bytes()[0] == MARKER_LOW_BYTE && words == [1, 1, 1, 0],
        assembly: None,
        end: 0,
        child_start: None,
        bytes,
    })
}

#[cfg(test)]
mod tests;
