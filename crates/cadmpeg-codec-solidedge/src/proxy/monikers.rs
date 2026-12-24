// SPDX-License-Identifier: Apache-2.0
//! Sequential `0x93`-tagged moniker header framing for `CLSID_JMTopologyProxy`
//! objects (`docs/formats/solidedge.md` §7.6).

use cadmpeg_core::decode::{bounded_len, View};

use crate::layout::{object_frame, topology_proxy};

/// Bit in the PSM object-frame flags word indicating an extra `u32` before
/// the payload length.
const FRAME_EXTENDED_FLAG: u32 = 0x8000_0000;
/// Offset of the flags word inside a PSM object frame.
const FRAME_FLAGS_OFFSET: usize = 8;
/// Bytes of one `u32`.
const WORD: usize = 4;
/// Bytes of one binary GUID.
pub(crate) const GUID_BYTES: usize = 16;
/// Bytes of one `(guid_index, face_index)` pair.
const PAIR_BYTES: usize = 8;
/// Bytes of the fixed footer between the moniker payload and the first
/// geometry class identifier: `0xFF`, 16-byte GUID, `u32 1`, `u32 count`,
/// `u32 flag`, `u8 2`.
const FOOTER_BYTES: usize = 30;
/// Maximum nesting depth for recursive `0x93` wrapper and list records.
// resource-cap: MAX_DEPTH = 2
const MAX_DEPTH: usize = 32;
/// Moniker tag byte marking a structured moniker node.
const TAG_MONIKER: u8 = 0x93;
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

/// A parsed `0x02 93 42 02` edge moniker record.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ParsedEdgeMoniker {
    pub(crate) guids: Vec<[u8; GUID_BYTES]>,
    pub(crate) sides: [Vec<(u32, u32)>; 2],
}

/// A parsed `0x01 93 42 02` face moniker record.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ParsedFaceMoniker {
    pub(crate) guids: Vec<[u8; GUID_BYTES]>,
    pub(crate) pairs: Vec<(u32, u32)>,
}

/// Selector name wrapping each start edge of a smooth (G1-tangent) edge chain.
const SMOOTH_EDGE_SEQ_NAME: &[u8] = b"SEGetSmoothEdgeSeq\0";
/// Flag pair stored on `0x07 93 20 00` selector wrapper nodes.
const SELECTOR_WRAPPER_FLAGS: [u8; 2] = [0x01, 0x01];

/// One leaf record yielded by walking a proxy header sequentially, paired with
/// its direct `0x07 93 20 00` selector name when flags equal `[0x01, 0x01]`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct FramedLeaf<'a> {
    leaf: Leaf<'a>,
    selector: Option<&'a [u8]>,
}

/// One leaf record yielded by walking a proxy header sequentially.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Leaf<'a> {
    Edge42(&'a [u8]),
    Edge43,
    Edge46,
    Face42(&'a [u8]),
    Face46,
    Other,
}

/// The byte offset of the `0xC8` root marker right after the PSM object frame.
fn header_start(bytes: &[u8]) -> Option<usize> {
    if View::u16_le_at(bytes, object_frame::TAG)? != object_frame::TAG_VALUE {
        return None;
    }
    let flags = View::u32_le_at(bytes, FRAME_FLAGS_OFFSET)?;
    let len_at = if flags & FRAME_EXTENDED_FLAG != 0 {
        FRAME_FLAGS_OFFSET.checked_add(2 * WORD)?
    } else {
        FRAME_FLAGS_OFFSET.checked_add(WORD)?
    };
    let start = len_at.checked_add(WORD)?;
    (bytes.get(start) == Some(&topology_proxy::MARKER_VALUE)).then_some(start)
}

/// Read one counted list of `(guid_index, face_index)` pairs bounded by
/// `limit`. Every `guid_index` must lie strictly below `guid_count`.
fn read_pair_list(
    bytes: &[u8],
    pos: usize,
    limit: usize,
    guid_count: usize,
    require_nonempty: bool,
) -> Option<(Vec<(u32, u32)>, usize)> {
    let count = usize::try_from(View::u32_le_at(bytes, pos)?).ok()?;
    if require_nonempty && count == 0 {
        return None;
    }
    let start = pos.checked_add(WORD)?;
    let avail = limit.checked_sub(start)?;
    let count = bounded_len(u64::try_from(count).ok()?, PAIR_BYTES, avail)?;
    let end = start.checked_add(count.checked_mul(PAIR_BYTES)?)?;
    let mut pairs = Vec::with_capacity(count);
    for pair_at in (start..end).step_by(PAIR_BYTES) {
        let guid_index = View::u32_le_at(bytes, pair_at)?;
        let face_index = View::u32_le_at(bytes, pair_at.checked_add(WORD)?)?;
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
    let count = usize::try_from(View::u32_le_at(bytes, pos)?).ok()?;
    if count == 0 {
        return None;
    }
    let start = pos.checked_add(WORD)?;
    let avail = limit.checked_sub(start)?;
    let count = bounded_len(u64::try_from(count).ok()?, GUID_BYTES, avail)?;
    let end = start.checked_add(count.checked_mul(GUID_BYTES)?)?;
    let mut guids = Vec::with_capacity(count);
    for guid_at in (start..end).step_by(GUID_BYTES) {
        let guid: [u8; GUID_BYTES] = bytes
            .get(guid_at..guid_at.checked_add(GUID_BYTES)?)?
            .try_into()
            .ok()?;
        guids.push(guid);
    }
    Some((guids, end))
}

/// Skip `count` `(guid_index, face_index)` pair lists starting at `pos`.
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

/// Walk one `0x93`-tagged node starting at `pos` and ending at or before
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
        if *bytes.get(pos.checked_add(1)?)? != TAG_MONIKER {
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
                cursor = walk_node(bytes, cursor, limit, step + 1, leaves)?;
            }
            return Some(cursor);
        }
        let sub = *bytes.get(pos.checked_add(2)?)?;
        let sub2 = *bytes.get(pos.checked_add(3)?)?;
        let after_tag = pos.checked_add(4)?;
        if kind == 0x07 && sub == 0x20 && sub2 == 0x00 {
            let name_len = usize::try_from(View::u32_le_at(bytes, after_tag)?).ok()?;
            let name_start = after_tag.checked_add(WORD)?;
            let name_end = name_start.checked_add(name_len)?;
            let next = name_end.checked_add(2)?;
            if next > limit {
                return None;
            }
            let flags = bytes.get(name_end..next)?;
            selector = if selector.is_none() && flags == SELECTOR_WRAPPER_FLAGS {
                bytes.get(name_start..name_end)
            } else {
                None
            };
            pos = next;
            step += 1;
            continue;
        }
        if kind == 0x08 && sub == 0x20 && sub2 == 0x00 {
            let mut cursor = after_tag;
            let mut blocks = 0_usize;
            while limit.checked_sub(cursor).is_some_and(|rem| rem >= 4)
                && bytes.get(cursor..cursor + 4) == Some(&[0x01, TAG_MONIKER, 0x00, 0x00])
            {
                cursor = walk_node(bytes, cursor, limit, step + 1, leaves)?;
                blocks += 1;
            }
            return (blocks > 0).then_some(cursor);
        }
        if kind == 0x0e && sub == 0x20 && sub2 == 0x00 {
            if View::u32_le_at(bytes, after_tag)? != 1 {
                return None;
            }
            let name_len =
                usize::try_from(View::u32_le_at(bytes, after_tag.checked_add(WORD)?)?).ok()?;
            let next = after_tag
                .checked_add(2 * WORD)?
                .checked_add(name_len)?
                .checked_add(VIRTUAL_WRAPPER_TAIL_BYTES)?;
            if next > limit {
                return None;
            }
            selector = None;
            pos = next;
            step += 1;
            continue;
        }
        if matches!(kind, 0x01 | 0x02) && sub2 == MONIKER_VERSION {
            let sentinel =
                bytes.get(after_tag.checked_add(WORD)?..after_tag.checked_add(2 * WORD)?)?;
            if sentinel != MONIKER_SENTINEL
                || bytes.get(after_tag.checked_add(2 * WORD)?) != Some(&MONIKER_GUID_FLAG)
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
                    if extra > limit.checked_sub(lists_start)? / WORD {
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
                    let lists_start = after_head.checked_add(2 * WORD)?;
                    let extra_lists = first_extra.checked_add(second_extra)?;
                    if extra_lists > limit.checked_sub(lists_start)? / WORD {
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
            if bytes.get(after_tag.checked_add(2 * WORD)?) != Some(&MONIKER_GUID_FLAG) {
                return None;
            }
            let (guids, after_guids) =
                read_guids(bytes, after_tag.checked_add(2 * WORD + 1)?, limit)?;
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

/// Walk the moniker header of `bytes` up to `first_class_at` and verify its
/// 30-byte footer matches `stated`.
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

/// The `0x02 93 42 02` edge moniker records in a sequentially framed proxy
/// header, in stored order. Returns `None` when the header does not frame
/// cleanly, holds another moniker tag, or does not carry `stated` records.
pub(crate) fn edge_monikers(
    bytes: &[u8],
    first_class_at: usize,
    stated: usize,
) -> Option<Vec<&[u8]>> {
    let leaves = walk_header(bytes, first_class_at, stated)?;
    let mut out = Vec::with_capacity(leaves.len());
    for entry in leaves {
        let Leaf::Edge42(raw) = entry.leaf else {
            return None;
        };
        out.push(raw);
    }
    (out.len() == stated && !out.is_empty()).then_some(out)
}

/// The `0x02 93 42 02` start-edge monikers of a framed `SEGetSmoothEdgeSeq`
/// selector proxy whose leaf count differs from `stated` (§7.6).
pub(crate) fn smooth_edge_seq_monikers(
    bytes: &[u8],
    first_class_at: usize,
    stated: usize,
) -> Option<Vec<&[u8]>> {
    let leaves = walk_header(bytes, first_class_at, stated)?;
    if leaves.is_empty() || leaves.len() == stated {
        return None;
    }
    let mut out = Vec::with_capacity(leaves.len());
    for entry in leaves {
        let Leaf::Edge42(raw) = entry.leaf else {
            return None;
        };
        if entry.selector != Some(SMOOTH_EDGE_SEQ_NAME) {
            return None;
        }
        out.push(raw);
    }
    Some(out)
}

/// The `0x01 93 42 02` face moniker records in a sequentially framed proxy
/// header, in stored order. Returns `None` when the header does not frame
/// cleanly, holds another moniker tag, or does not carry `stated` records.
pub(crate) fn face_monikers(
    bytes: &[u8],
    first_class_at: usize,
    stated: usize,
) -> Option<Vec<&[u8]>> {
    let leaves = walk_header(bytes, first_class_at, stated)?;
    let mut out = Vec::with_capacity(leaves.len());
    for entry in leaves {
        let Leaf::Face42(raw) = entry.leaf else {
            return None;
        };
        out.push(raw);
    }
    (out.len() == stated && !out.is_empty()).then_some(out)
}

/// Validate a `0x42` moniker record prefix and read its GUID array.
fn parse_42_head(raw: &[u8], kind: u8) -> Option<(Vec<[u8; GUID_BYTES]>, usize)> {
    if raw.len() < MONIKER_PREFIX_BYTES
        || raw.get(..4) != Some(&[kind, TAG_MONIKER, 0x42, MONIKER_VERSION])
        || raw.get(8..12) != Some(&MONIKER_SENTINEL)
        || raw.get(12) != Some(&MONIKER_GUID_FLAG)
    {
        return None;
    }
    read_guids(raw, MONIKER_GUID_COUNT_OFFSET, raw.len())
}

/// Parse one preserved `0x02 93 42 02` edge moniker slice.
pub(crate) fn parse_edge_moniker(raw: &[u8]) -> Option<ParsedEdgeMoniker> {
    let (guids, after_guids) = parse_42_head(raw, 0x02)?;
    let (side0, after_first) = read_pair_list(raw, after_guids, raw.len(), guids.len(), true)?;
    let (side1, end) = read_pair_list(raw, after_first, raw.len(), guids.len(), true)?;
    (end == raw.len()).then_some(ParsedEdgeMoniker {
        guids,
        sides: [side0, side1],
    })
}

/// Parse one preserved `0x01 93 42 02` face moniker slice.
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
    let parts: Vec<&str> = text.split('-').collect();
    let [p0, p1, p2, p3, p4] = parts.as_slice() else {
        return None;
    };
    if p0.len() != 8 || p1.len() != 4 || p2.len() != 4 || p3.len() != 4 || p4.len() != 12 {
        return None;
    }
    let mut out = [0_u8; GUID_BYTES];
    out[0..4].copy_from_slice(&u32::from_str_radix(p0, 16).ok()?.to_le_bytes());
    out[4..6].copy_from_slice(&u16::from_str_radix(p1, 16).ok()?.to_le_bytes());
    out[6..8].copy_from_slice(&u16::from_str_radix(p2, 16).ok()?.to_le_bytes());
    for (slot, chunk) in (8..10).zip(p3.as_bytes().chunks_exact(2)) {
        out[slot] = u8::from_str_radix(std::str::from_utf8(chunk).ok()?, 16).ok()?;
    }
    for (slot, chunk) in (10..16).zip(p4.as_bytes().chunks_exact(2)) {
        out[slot] = u8::from_str_radix(std::str::from_utf8(chunk).ok()?, 16).ok()?;
    }
    Some(out)
}

/// Format a 16-byte mixed-endian binary GUID as lowercase hyphenated text.
pub(crate) fn format_guid(guid: &[u8; GUID_BYTES]) -> String {
    let d1 = View::u32_le_at(guid, 0).unwrap_or(0);
    let d2 = View::u16_le_at(guid, 4).unwrap_or(0);
    let d3 = View::u16_le_at(guid, 6).unwrap_or(0);
    format!(
        "{d1:08x}-{d2:04x}-{d3:04x}-{:02x}{:02x}-{:02x}{:02x}{:02x}{:02x}{:02x}{:02x}",
        guid[8], guid[9], guid[10], guid[11], guid[12], guid[13], guid[14], guid[15]
    )
}
