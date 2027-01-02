// SPDX-License-Identifier: Apache-2.0
//! The `A3 FF` / `62 00` scene tree of `BagRep` nodes and representation spans.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::ops::Range;

use cadmpeg_core::decode::{index_from_u32, View, WorkBudget};

/// Child opcode of a nested `BagRep` node.
const NODE: u8 = 0x62;
/// Child opcode of a `3DRep` tessellation span.
pub const MESH_SPAN: u8 = 0x95;
/// Child opcode of an auxiliary container span.
const ALT_SPAN: u8 = 0x93;
/// Maximum node nesting.
// resource-cap: MAX_NODE_DEPTH = 2
const MAX_NODE_DEPTH: usize = 64;
/// Maximum child entries in one tree.
// resource-cap: MAX_CHILDREN = 2
const MAX_CHILDREN: usize = 65_536;

/// One representation span of the tree.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Span {
    /// The child opcode.
    pub opcode: u8,
    /// The span's bytes after its length field.
    pub body: Range<usize>,
    /// Whether the node that holds the span and all its ancestors are shown.
    pub visible: bool,
    /// The entity identifier of the node that holds the span.
    pub entity_id: u32,
}

/// The spans of a tree, with the place where the walk stopped.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Tree {
    /// Spans in stream order.
    pub spans: Vec<Span>,
    /// Nodes read.
    pub nodes: usize,
    /// Nodes that their own visibility byte hides.
    pub hidden_nodes: usize,
    /// Offset of the first structure that the walk could not read.
    pub stopped: Option<usize>,
    /// Whether the walk reached its depth, child or work bound.
    pub capped: bool,
}

/// The offset of the root node when `stream` starts a scene tree.
pub fn root_offset(stream: &[u8]) -> Option<usize> {
    match stream.get(..2)? {
        [0xa3, 0xff] => Some(6),
        [0x62, 0x00 | 0xff] => Some(2),
        _ => None,
    }
}

/// Walks the tree whose root node starts at `start`.
pub fn walk(stream: &[u8], start: usize, work: &WorkBudget) -> Tree {
    let mut walk = Walk {
        stream,
        work,
        children: 0,
        tree: Tree::default(),
    };
    if let Err(at) = walk.node(start, 0, true) {
        walk.tree.stopped = Some(at);
    }
    walk.tree
}

struct Walk<'a> {
    stream: &'a [u8],
    work: &'a WorkBudget,
    children: usize,
    tree: Tree,
}

/// The offset of a node marker within `window` bytes from `start`.
pub fn marker(stream: &[u8], start: usize, window: usize) -> Option<usize> {
    (start..start.checked_add(window)?).find(|&at| {
        matches!(
            at.checked_add(3).and_then(|end| stream.get(at..end)),
            Some([0x04 | 0x0c, 0xfd | 0xff, 0xff])
        )
    })
}

impl Walk<'_> {
    /// Reads one node and returns the offset after its last child.
    fn node(&mut self, start: usize, depth: usize, shown: bool) -> Result<usize, usize> {
        if depth >= MAX_NODE_DEPTH || !self.work.charge() {
            self.tree.capped = true;
            return Err(start);
        }
        let header = marker(self.stream, start, 8).ok_or(start)?;
        let (visible, entity_id, count, mut at) = self.header(header, depth).ok_or(header)?;
        self.tree.nodes = self.tree.nodes.checked_add(1).ok_or(header)?;
        if !visible {
            self.tree.hidden_nodes = self.tree.hidden_nodes.checked_add(1).ok_or(header)?;
        }
        let visible = shown && visible;
        for _ in 0..count {
            if self.children >= MAX_CHILDREN || !self.work.charge() {
                self.tree.capped = true;
                return Err(at);
            }
            self.children = self.children.checked_add(1).ok_or(at)?;
            at = self.child(at, depth, visible, entity_id)?;
        }
        Ok(at)
    }

    /// The visibility, entity identifier, child count and first child of the
    /// node whose marker is at `header`.
    fn header(&mut self, header: usize, depth: usize) -> Option<(bool, u32, usize, usize)> {
        let stream = self.stream;
        let entity_id = View::u32_le_at(stream, header.checked_add(28)?)?;
        let visible_byte = *stream.get(header.checked_add(34)?)?;
        // A root node carrying `ff ff 00` at header+32..35 is not treated as
        // hidden; non-root nodes keep zero as hidden because the `ff ff` pair
        // has no established meaning off the root.
        let visible = visible_byte != 0
            || (depth == 0
                && stream.get(header.checked_add(32)?..header.checked_add(35)?)
                    == Some(&[0xff, 0xff, 0x00]));
        let (count_at, first) = match *stream.get(header.checked_add(35)?)? {
            0 => (header.checked_add(38)?, header.checked_add(42)?),
            1 => {
                let mut at = header.checked_add(38)?;
                while !matches!(
                    stream.get(at..at.checked_add(3)?)?,
                    [0x01 | 0x02, 0x00, 0xff]
                ) {
                    if !self.work.charge() {
                        self.tree.capped = true;
                        return None;
                    }
                    at = at.checked_add(1)?;
                }
                (at.checked_add(3)?, at.checked_add(7)?)
            }
            _ => return None,
        };
        let count = index_from_u32(View::u32_le_at(stream, count_at)?);
        Some((visible, entity_id, count, first))
    }

    fn child(
        &mut self,
        mut at: usize,
        depth: usize,
        visible: bool,
        entity_id: u32,
    ) -> Result<usize, usize> {
        let stream = self.stream;
        let byte = |offset: usize| {
            at.checked_add(offset)
                .and_then(|at| stream.get(at))
                .copied()
        };
        if byte(0) == Some(0x01)
            && matches!(byte(1), Some(0..=4 | 7))
            && matches!(
                byte(2),
                Some(NODE | MESH_SPAN | ALT_SPAN | 0x73 | 0x64 | 0x78)
            )
        {
            at = at.checked_add(1).ok_or(at)?;
        }
        let opcode = at
            .checked_add(1)
            .and_then(|at| stream.get(at))
            .copied()
            .ok_or(at)?;
        if opcode == NODE {
            let next = depth.checked_add(1).ok_or(at)?;
            let start = at.checked_add(2).ok_or(at)?;
            return self.node(start, next, visible);
        }
        let (body, end) = match opcode {
            MESH_SPAN | ALT_SPAN | 0x73 | 0xa1 => self.span_bounds(at, opcode).ok_or(at)?,
            0x64 | 0x78 => self.auxiliary_bounds(at).ok_or(at)?,
            _ => return Err(at),
        };
        self.tree.spans.push(Span {
            opcode,
            body: body..end,
            visible,
            entity_id,
        });
        Ok(end)
    }

    fn span_bounds(&self, at: usize, opcode: u8) -> Option<(usize, usize)> {
        let short = *self.stream.get(at.checked_add(2)?)?;
        let (body, end) = if short == 0xff {
            let length = index_from_u32(View::u32_le_at(self.stream, at.checked_add(3)?)?);
            let mut end = at.checked_add(3)?.checked_add(length)?;
            if opcode == MESH_SPAN && self.stream.get(end.checked_sub(1)?) == Some(&0xff) {
                end = end.checked_add(4)?;
            }
            (at.checked_add(7)?, end)
        } else {
            let body = at.checked_add(3)?;
            (body, body.checked_add(usize::from(short))?)
        };
        (body <= end && end <= self.stream.len()).then_some((body, end))
    }

    fn auxiliary_bounds(&self, at: usize) -> Option<(usize, usize)> {
        if *self.stream.get(at.checked_add(2)?)? != 0xff {
            return None;
        }
        let stored = View::u32_le_at(self.stream, at.checked_add(3)?)?;
        let length = index_from_u32(stored.cast_signed().unsigned_abs());
        let body = at.checked_add(7)?;
        let end = at.checked_add(1)?.checked_add(length)?;
        (body <= end && end <= self.stream.len()).then_some((body, end))
    }
}
