// SPDX-License-Identifier: Apache-2.0
//! Sequential moniker header framing for `CLSID_JMTopologyProxy`
//! objects (`docs/formats/solidedge.md` §7.6).
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]
#![cfg_attr(not(test), deny(clippy::disallowed_methods))]
#![cfg_attr(not(test), deny(clippy::indexing_slicing))]

use cadmpeg_core::bytes::take_at;
use cadmpeg_core::decode::{bounded_len, View};
use cadmpeg_core::text::{guid_bytes, swap_guid_fields};

use crate::layout::{object_frame, topology_proxy};

const FRAME_EXTENDED_FLAG: u32 = 0x8000_0000;
const FRAME_FLAGS_OFFSET: usize = 8;
const WORD: usize = 4;
const TWO_WORDS: usize = 2 * WORD;
const OTHER_GUID_COUNT_OFFSET: usize = TWO_WORDS + 1;
pub(crate) const GUID_BYTES: usize = 16;
const PAIR_BYTES: usize = 8;
/// Bytes of the fixed footer between the moniker payload and the first
/// geometry class identifier: `0xFF`, 16-byte GUID, `u32 1`, `u32 count`,
/// `u32 flag`, `u8 2`.
const FOOTER_BYTES: usize = 30;
/// Maximum nesting depth for recursive wrapper and list records.
// resource-cap: MAX_DEPTH = 2
const MAX_DEPTH: usize = 32;
/// Bit set in every variant byte whose node forms are known (§7.6).
const VARIANT_FLAG: u8 = 0x80;
/// Version byte of `0x01`/`0x02` moniker records.
const MONIKER_VERSION: u8 = 0x02;
/// Sentinel bytes in `0x01`/`0x02` moniker records.
const MONIKER_SENTINEL: [u8; 4] = [0xff; 4];
/// Flag byte preceding the GUID count.
const MONIKER_GUID_FLAG: u8 = 0x02;
/// Bytes from the start of a `0x01`/`0x02` moniker record to its first GUID.
const MONIKER_PREFIX_BYTES: usize = 17;
/// Offset of the GUID count inside a `0x01`/`0x02` moniker record.
const MONIKER_GUID_COUNT_OFFSET: usize = 13;
/// Bytes of the `0x0e` wrapper suffix after the counted name: one zero byte,
/// a 16-byte GUID, a `u32`, and two flag bytes.
const VIRTUAL_WRAPPER_TAIL_BYTES: usize = 23;
/// Offset of the `0x02` footer marker and its trailing count words.
const FOOTER_MARKER: u8 = 0xff;
const FOOTER_ONE_OFFSET: usize = 17;
const FOOTER_COUNT_OFFSET: usize = 21;
const FOOTER_FLAG_OFFSET: usize = 25;
const FOOTER_END_OFFSET: usize = 29;
const FOOTER_END_VALUE: u8 = 0x02;

/// A parsed `0x02 vv 42 02` edge moniker record.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ParsedEdgeMoniker {
    pub(crate) guids: Vec<[u8; GUID_BYTES]>,
    pub(crate) sides: [Vec<(u32, u32)>; 2],
}

/// A parsed `0x01 vv 42 02` face moniker record.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ParsedFaceMoniker {
    pub(crate) guids: Vec<[u8; GUID_BYTES]>,
    pub(crate) pairs: Vec<(u32, u32)>,
}

const SMOOTH_EDGE_SEQ_NAME: &[u8] = b"SEGetSmoothEdgeSeq\0";
/// Flag pair stored on `0x07 vv 20 00` selector wrapper nodes.
const SELECTOR_WRAPPER_FLAGS: [u8; 2] = [0x01, 0x01];

/// One leaf record yielded by walking a proxy header sequentially, paired with
/// its direct `0x07 vv 20 00` selector name when flags equal `[0x01, 0x01]`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct FramedLeaf<'a> {
    leaf: Leaf<'a>,
    selector: Option<&'a [u8]>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Leaf<'a> {
    Edge42(&'a [u8]),
    Edge43,
    Edge46,
    Face42(&'a [u8]),
    Face46,
    Other,
}

impl<'a> Leaf<'a> {
    /// The bytes of a `0x02 vv 42 02` record.
    fn edge(self) -> Option<&'a [u8]> {
        match self {
            Self::Edge42(raw) => Some(raw),
            _ => None,
        }
    }

    /// The bytes of a `0x01 vv 42 02` record.
    fn face(self) -> Option<&'a [u8]> {
        match self {
            Self::Face42(raw) => Some(raw),
            _ => None,
        }
    }
}

/// Whether `byte`, stored after a node kind, names a variant with known node forms.
pub(crate) fn is_read_variant(byte: u8) -> bool {
    byte & VARIANT_FLAG != 0
}

/// The byte offset of the `0xC8` root marker right after the PSM object frame.
fn header_start(bytes: &[u8]) -> Option<usize> {
    if View::u16_le_at(bytes, object_frame::TAG)? != object_frame::TAG_VALUE {
        return None;
    }
    let flags = View::u32_le_at(bytes, FRAME_FLAGS_OFFSET)?;
    let len_at = if flags & FRAME_EXTENDED_FLAG != 0 {
        FRAME_FLAGS_OFFSET.checked_add(TWO_WORDS)?
    } else {
        FRAME_FLAGS_OFFSET.checked_add(WORD)?
    };
    let start = len_at.checked_add(WORD)?;
    (bytes.get(start) == Some(&topology_proxy::MARKER_VALUE)).then_some(start)
}

/// Whether a `0x01 vv 00 00` list node starts at `pos`.
fn starts_list(bytes: &[u8], pos: usize) -> bool {
    bytes
        .get(pos..)
        .and_then(<[u8]>::first_chunk)
        .is_some_and(|&[kind, variant, tag, layout]| {
            [kind, tag, layout] == [0x01, 0x00, 0x00] && is_read_variant(variant)
        })
}

fn read_pair_list(
    bytes: &[u8],
    pos: usize,
    limit: usize,
    guid_count: usize,
    require_nonempty: bool,
) -> Option<(Vec<(u32, u32)>, usize)> {
    let (rows, end) = crate::counted_span(bytes.get(..limit)?, pos, PAIR_BYTES)?;
    if require_nonempty && rows.is_empty() {
        return None;
    }
    let mut pairs = Vec::new();
    for pair in rows.chunks_exact(PAIR_BYTES) {
        let guid_index = View::u32_le_at(pair, 0)?;
        let face_index = View::u32_le_at(pair, WORD)?;
        if usize::try_from(guid_index).ok()? >= guid_count {
            return None;
        }
        pairs.push((guid_index, face_index));
    }
    Some((pairs, end))
}

/// Read the GUID count and GUID array after the 13-byte `0x01`/`0x02` prefix,
/// returning `(guids, next_offset)`.
fn read_guids(bytes: &[u8], pos: usize, limit: usize) -> Option<(Vec<[u8; GUID_BYTES]>, usize)> {
    let (rows, end) = crate::counted_span(bytes.get(..limit)?, pos, GUID_BYTES)?;
    let (guids, []) = rows.as_chunks() else {
        return None;
    };
    (!guids.is_empty()).then(|| (guids.to_vec(), end))
}

fn skip_pair_lists(
    bytes: &[u8],
    mut pos: usize,
    limit: usize,
    guid_count: usize,
    lists: usize,
) -> Option<usize> {
    for _ in 0..lists {
        let (_, next) = read_pair_list(bytes, pos, limit, guid_count, false)?;
        pos = next;
    }
    Some(pos)
}

/// Walk one moniker node starting at `pos` and ending at or before
/// `limit`, pushing leaf moniker records in stored order.
fn walk_node<'a>(
    bytes: &'a [u8],
    mut pos: usize,
    limit: usize,
    depth: usize,
    leaves: &mut Vec<FramedLeaf<'a>>,
) -> Option<usize> {
    if depth > MAX_DEPTH {
        return None;
    }
    let mut step = depth;
    let mut selector: Option<&'a [u8]> = None;
    loop {
        if step > MAX_DEPTH {
            return None;
        }
        let kind = *bytes.get(pos)?;
        if !is_read_variant(*bytes.get(pos.checked_add(1)?)?) {
            return None;
        }
        if kind == 0x01
            && bytes.get(pos.checked_add(2)?..pos.checked_add(4)?) == Some(&[0x00, 0x00])
        {
            let count = usize::try_from(View::u32_le_at(bytes, pos.checked_add(4)?)?).ok()?;
            let mut cursor = pos.checked_add(8)?;
            let avail = limit.checked_sub(cursor)?;
            let count = bounded_len(u64::try_from(count).ok()?, 4, avail)?;
            for _ in 0..count {
                cursor = walk_node(bytes, cursor, limit, step.checked_add(1)?, leaves)?;
            }
            return Some(cursor);
        }
        let sub = *bytes.get(pos.checked_add(2)?)?;
        let sub2 = *bytes.get(pos.checked_add(3)?)?;
        let after_tag = pos.checked_add(4)?;
        if kind == 0x07 && sub == 0x20 && sub2 == 0x00 {
            let (name, name_end) = crate::counted_span(bytes, after_tag, 1)?;
            let mut next = name_end;
            let flags = take_at(bytes, &mut next, 2)?;
            if next > limit {
                return None;
            }
            selector = if selector.is_none() && flags == SELECTOR_WRAPPER_FLAGS {
                Some(name)
            } else {
                None
            };
            pos = next;
            step = step.checked_add(1)?;
            continue;
        }
        if kind == 0x08 && sub == 0x20 && sub2 == 0x00 {
            let mut cursor = after_tag;
            let mut blocks = 0_usize;
            while limit.checked_sub(cursor).is_some_and(|rem| rem >= 4)
                && starts_list(bytes, cursor)
            {
                cursor = walk_node(bytes, cursor, limit, step.checked_add(1)?, leaves)?;
                blocks = blocks.checked_add(1)?;
            }
            return (blocks > 0).then_some(cursor);
        }
        if kind == 0x0e && sub == 0x20 && sub2 == 0x00 {
            if View::u32_le_at(bytes, after_tag)? != 1 {
                return None;
            }
            let (_, name_end) = crate::counted_span(bytes, after_tag.checked_add(WORD)?, 1)?;
            let next = name_end.checked_add(VIRTUAL_WRAPPER_TAIL_BYTES)?;
            if next > limit {
                return None;
            }
            selector = None;
            pos = next;
            step = step.checked_add(1)?;
            continue;
        }
        if matches!(kind, 0x01 | 0x02) && sub2 == MONIKER_VERSION {
            let sentinel =
                bytes.get(after_tag.checked_add(WORD)?..after_tag.checked_add(TWO_WORDS)?)?;
            if sentinel != MONIKER_SENTINEL
                || bytes.get(after_tag.checked_add(TWO_WORDS)?) != Some(&MONIKER_GUID_FLAG)
            {
                return None;
            }
            let (guids, after_guids) =
                read_guids(bytes, pos.checked_add(MONIKER_GUID_COUNT_OFFSET)?, limit)?;
            let guid_count = guids.len();
            match (kind, sub) {
                (0x01, 0x42) => {
                    let (_, end) = read_pair_list(bytes, after_guids, limit, guid_count, true)?;
                    leaves.push(FramedLeaf {
                        leaf: Leaf::Face42(bytes.get(pos..end)?),
                        selector,
                    });
                    return Some(end);
                }
                (0x01, 0x46) => {
                    let (_, after_first) =
                        read_pair_list(bytes, after_guids, limit, guid_count, false)?;
                    let extra = usize::try_from(View::u32_le_at(bytes, after_first)?).ok()?;
                    let lists_start = after_first.checked_add(WORD)?;
                    if extra > limit.checked_sub(lists_start)?.checked_div(WORD)? {
                        return None;
                    }
                    let end = skip_pair_lists(bytes, lists_start, limit, guid_count, extra)?;
                    leaves.push(FramedLeaf {
                        leaf: Leaf::Face46,
                        selector,
                    });
                    return Some(end);
                }
                (0x02, 0x42) => {
                    let (_, after_first) =
                        read_pair_list(bytes, after_guids, limit, guid_count, true)?;
                    let (_, end) = read_pair_list(bytes, after_first, limit, guid_count, true)?;
                    leaves.push(FramedLeaf {
                        leaf: Leaf::Edge42(bytes.get(pos..end)?),
                        selector,
                    });
                    return Some(end);
                }
                (0x02, 0x43) => {
                    let end = skip_pair_lists(bytes, after_guids, limit, guid_count, 3)?;
                    leaves.push(FramedLeaf {
                        leaf: Leaf::Edge43,
                        selector,
                    });
                    return Some(end);
                }
                (0x02, 0x46) => {
                    let after_head = skip_pair_lists(bytes, after_guids, limit, guid_count, 2)?;
                    let first_extra = usize::try_from(View::u32_le_at(bytes, after_head)?).ok()?;
                    let second_extra =
                        usize::try_from(View::u32_le_at(bytes, after_head.checked_add(WORD)?)?)
                            .ok()?;
                    let lists_start = after_head.checked_add(TWO_WORDS)?;
                    let extra_lists = first_extra.checked_add(second_extra)?;
                    if extra_lists > limit.checked_sub(lists_start)?.checked_div(WORD)? {
                        return None;
                    }
                    let end = skip_pair_lists(bytes, lists_start, limit, guid_count, extra_lists)?;
                    leaves.push(FramedLeaf {
                        leaf: Leaf::Edge46,
                        selector,
                    });
                    return Some(end);
                }
                _ => return None,
            }
        }
        if kind == 0x04 && matches!((sub, sub2), (0x49, 0x02) | (0x41, 0x06)) {
            if bytes.get(after_tag.checked_add(TWO_WORDS)?) != Some(&MONIKER_GUID_FLAG) {
                return None;
            }
            let (guids, after_guids) = read_guids(
                bytes,
                after_tag.checked_add(OTHER_GUID_COUNT_OFFSET)?,
                limit,
            )?;
            let (_, end) = read_pair_list(bytes, after_guids, limit, guids.len(), false)?;
            leaves.push(FramedLeaf {
                leaf: Leaf::Other,
                selector,
            });
            return Some(end);
        }
        return None;
    }
}

fn walk_header(bytes: &[u8], first_class_at: usize, stated: usize) -> Option<Vec<FramedLeaf<'_>>> {
    let start = header_start(bytes)?;
    if start >= first_class_at || first_class_at > bytes.len() {
        return None;
    }
    let mut leaves = Vec::new();
    let end = walk_node(bytes, start.checked_add(1)?, first_class_at, 0, &mut leaves)?;
    if first_class_at.checked_sub(end)? != FOOTER_BYTES {
        return None;
    }
    let footer = bytes.get(end..first_class_at)?;
    if footer.first() != Some(&FOOTER_MARKER)
        || View::u32_le_at(footer, FOOTER_ONE_OFFSET)? != 1
        || usize::try_from(View::u32_le_at(footer, FOOTER_COUNT_OFFSET)?).ok()? != stated
        || !matches!(View::u32_le_at(footer, FOOTER_FLAG_OFFSET)?, 0 | 1)
        || footer.get(FOOTER_END_OFFSET) != Some(&FOOTER_END_VALUE)
    {
        return None;
    }
    Some(leaves)
}

/// Which moniker records to extract from a sequentially framed proxy header.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum MonikerQuery {
    /// `0x02 vv 42 02` edge monikers matching `stated` 1-to-1.
    Edge,
    /// `0x01 vv 42 02` face monikers matching `stated` 1-to-1.
    Face,
    /// `0x02 vv 42 02` start-edge monikers wrapped by `SEGetSmoothEdgeSeq`
    /// whose leaf count differs from `stated` (§7.6).
    SmoothEdgeSeq,
}

/// Extract moniker slices from a sequentially framed proxy header according to
/// `query`. Returns `None` when the header does not frame cleanly, holds
/// another moniker tag, or disagrees with the expected leaf count.
pub(crate) fn monikers(
    bytes: &[u8],
    first_class_at: usize,
    stated: usize,
    query: MonikerQuery,
) -> Option<Vec<&[u8]>> {
    let leaves = walk_header(bytes, first_class_at, stated)?;
    let count_ok = match query {
        MonikerQuery::Edge | MonikerQuery::Face => leaves.len() == stated,
        MonikerQuery::SmoothEdgeSeq => leaves.len() != stated,
    };
    if leaves.is_empty() || !count_ok {
        return None;
    }
    leaves
        .into_iter()
        .map(|entry| match query {
            MonikerQuery::Edge => entry.leaf.edge(),
            MonikerQuery::Face => entry.leaf.face(),
            MonikerQuery::SmoothEdgeSeq => {
                let raw = entry.leaf.edge()?;
                (entry.selector == Some(SMOOTH_EDGE_SEQ_NAME)).then_some(raw)
            }
        })
        .collect()
}

/// Validate a `0x42` moniker record prefix and read its GUID array.
fn parse_42_head(raw: &[u8], kind: u8) -> Option<(Vec<[u8; GUID_BYTES]>, usize)> {
    if raw.len() < MONIKER_PREFIX_BYTES
        || raw.first() != Some(&kind)
        || !raw.get(1).copied().is_some_and(is_read_variant)
        || raw.get(2..4) != Some(&[0x42, MONIKER_VERSION])
        || raw.get(8..12) != Some(&MONIKER_SENTINEL)
        || raw.get(12) != Some(&MONIKER_GUID_FLAG)
    {
        return None;
    }
    read_guids(raw, MONIKER_GUID_COUNT_OFFSET, raw.len())
}

/// Parse one preserved `0x02 vv 42 02` edge moniker slice.
pub(crate) fn parse_edge_moniker(raw: &[u8]) -> Option<ParsedEdgeMoniker> {
    let (guids, after_guids) = parse_42_head(raw, 0x02)?;
    let (side0, after_first) = read_pair_list(raw, after_guids, raw.len(), guids.len(), true)?;
    let (side1, end) = read_pair_list(raw, after_first, raw.len(), guids.len(), true)?;
    (end == raw.len()).then_some(ParsedEdgeMoniker {
        guids,
        sides: [side0, side1],
    })
}

/// Parse one preserved `0x01 vv 42 02` face moniker slice.
pub(crate) fn parse_face_moniker(raw: &[u8]) -> Option<ParsedFaceMoniker> {
    let (guids, after_guids) = parse_42_head(raw, 0x01)?;
    let (pairs, end) = read_pair_list(raw, after_guids, raw.len(), guids.len(), true)?;
    (end == raw.len()).then_some(ParsedFaceMoniker { guids, pairs })
}

/// Parse an ASCII GUID from `MONIKER/GUID_TABLE_ATTRIB` (with optional braces
/// and trailing NUL bytes) into the mixed-endian 16-byte form stored in proxy
/// monikers.
pub(crate) fn parse_guid_ascii(raw: &[u8]) -> Option<[u8; GUID_BYTES]> {
    let text = std::str::from_utf8(raw)
        .ok()?
        .trim_matches(|ch: char| ch == '\0' || ch == '{' || ch == '}' || ch.is_ascii_whitespace());
    guid_bytes(text).map(swap_guid_fields)
}
