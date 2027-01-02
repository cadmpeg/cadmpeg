// SPDX-License-Identifier: Apache-2.0
//! `SceneGraph` stream classification, nested `V5_CFV2` inventory, and
//! `A3 FF` `BagRep`/`3DRep` scene-tree walk (`catia.md` §3.6).

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]
#![cfg_attr(not(test), deny(clippy::disallowed_methods))]
#![cfg_attr(not(test), deny(clippy::indexing_slicing))]

use cadmpeg_core::decode::{index_from_u32, View, WorkBudget};
use cadmpeg_ir::report::loss::LossNote;

use crate::container::{self, OUTER_MAGIC};
use crate::dialect::CgrDialect;
use crate::loss::CgrLossCode;

/// Two-byte prefix opening a `BagRep`/`3DRep` scene tree.
const BAGREP_MAGIC: [u8; 2] = [0xa3, 0xff];
/// Initial byte offset of the root `BagRep` node after the `A3 FF` header.
const BAGREP_ROOT_OFFSET: usize = 6;
/// Short `BagRep` header marker (`04 FD FF`).
const BAGREP_MARKER_FD: [u8; 3] = [0x04, 0xfd, 0xff];
/// Alternate `BagRep` header marker (`04 FF FF`).
const BAGREP_MARKER_FF: [u8; 3] = [0x04, 0xff, 0xff];
/// Minimum length of the short `BagRep` header (`child_count: u32le` at `+38`).
const BAGREP_SHORT_HEADER_LEN: usize = 42;
/// Maximum `BagRep` recursion depth.
// resource-cap: MAX_BAGREP_DEPTH = 2
const MAX_BAGREP_DEPTH: usize = 64;
/// Maximum child entries walked across one `BagRep` scene tree.
// resource-cap: MAX_BAGREP_CHILDREN = 2
const MAX_BAGREP_CHILDREN: usize = 65_536;
/// Maximum number of leading header bytes recorded as hex for opaque payloads.
const OPAQUE_HEADER_PREVIEW_BYTES: usize = 16;

/// Summary of one nested `V5_CFV2` stream store inside `SceneGraph`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct NestedStoreInfo {
    pub(crate) stream_names: Vec<String>,
    pub(crate) total_logical_bytes: u64,
}

/// Counts collected from walking an `A3 FF` `BagRep`/`3DRep` scene tree.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct BagRepStats {
    pub(crate) bagrep_nodes: usize,
    pub(crate) visible_nodes: usize,
    pub(crate) hidden_nodes: usize,
    pub(crate) sphere_flagged_nodes: usize,
    pub(crate) rep3d_spans: usize,
    pub(crate) auxiliary_spans: usize,
    pub(crate) capped: bool,
    pub(crate) complete: bool,
}

/// Classified payload inside the outer `SceneGraph` logical stream.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum SceneGraphKind {
    NestedV5(NestedStoreInfo),
    BagRep(BagRepStats),
    Opaque {
        header_hex: String,
        zlib_header: bool,
    },
}

/// Full inspection result for the outer `SceneGraph` stream.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct SceneGraphInfo {
    pub(crate) byte_len: usize,
    pub(crate) kind: SceneGraphKind,
}

impl SceneGraphInfo {
    pub(crate) fn dialect(&self) -> CgrDialect {
        match &self.kind {
            SceneGraphKind::NestedV5(_) => CgrDialect::V5Cfv2Nested,
            SceneGraphKind::BagRep(_) => CgrDialect::V5Cfv2BagRep,
            SceneGraphKind::Opaque { .. } => CgrDialect::V5Cfv2,
        }
    }

    pub(crate) fn summary_note(&self) -> String {
        match &self.kind {
            SceneGraphKind::NestedV5(store) => format!(
                "SceneGraph nested V5_CFV2 store: {} stream(s), {} logical byte(s)",
                store.stream_names.len(),
                store.total_logical_bytes
            ),
            SceneGraphKind::BagRep(stats) => format!(
                "SceneGraph A3 FF BagRep tree: {} node(s) ({} visible, {} hidden), {} 3DRep span(s), {} auxiliary span(s), complete={}",
                stats.bagrep_nodes,
                stats.visible_nodes,
                stats.hidden_nodes,
                stats.rep3d_spans,
                stats.auxiliary_spans,
                stats.complete
            ),
            SceneGraphKind::Opaque {
                header_hex,
                zlib_header,
            } => format!(
                "SceneGraph payload: {} byte(s), header={header_hex}, zlib_header={zlib_header}",
                self.byte_len
            ),
        }
    }
}

/// Classifies the reconstructed `SceneGraph` logical stream.
pub(crate) fn inspect(
    bytes: &[u8],
    work: &WorkBudget,
    losses: &mut Vec<LossNote>,
) -> SceneGraphInfo {
    if bytes.starts_with(OUTER_MAGIC) {
        let mut ignored = Vec::new();
        if let Some(dir) = container::parse_outer_directory(bytes, 0, &mut ignored) {
            let stream_names = dir
                .descriptors
                .iter()
                .filter(|d| !d.name.is_empty())
                .map(|d| d.name.clone())
                .collect();
            let total_logical_bytes = dir.descriptors.iter().fold(0_u64, |acc, d| {
                acc.checked_add(u64::from(d.logical_len)).unwrap_or(acc)
            });
            if dir.capped {
                losses.push(
                    CgrLossCode::BodyScanCapped
                        .note("nested V5_CFV2 directory inside SceneGraph reached its scan bound"),
                );
            }
            return SceneGraphInfo {
                byte_len: bytes.len(),
                kind: SceneGraphKind::NestedV5(NestedStoreInfo {
                    stream_names,
                    total_logical_bytes,
                }),
            };
        }
    }

    if bytes.len() >= 20 && bytes.get(0..2) == Some(&BAGREP_MAGIC) {
        let mut stats = BagRepStats::default();
        let mut seen_children = 0usize;
        let complete = walk_bagrep(
            bytes,
            BAGREP_ROOT_OFFSET,
            0,
            work,
            &mut seen_children,
            &mut stats,
        )
        .is_some();
        stats.complete = complete;
        if stats.capped {
            losses.push(
                CgrLossCode::BodyScanCapped
                    .note("A3 FF BagRep scene-tree walk reached its depth, child, or work bound"),
            );
        }
        return SceneGraphInfo {
            byte_len: bytes.len(),
            kind: SceneGraphKind::BagRep(stats),
        };
    }

    let preview_len = bytes.len().min(OPAQUE_HEADER_PREVIEW_BYTES);
    let header_hex = container::hex_lower(bytes.get(..preview_len).unwrap_or(&[]));
    let zlib_header = has_zlib_header(bytes);
    SceneGraphInfo {
        byte_len: bytes.len(),
        kind: SceneGraphKind::Opaque {
            header_hex,
            zlib_header,
        },
    }
}

fn has_zlib_header(bytes: &[u8]) -> bool {
    matches!(bytes.get(..2), Some([0x78, 0x01 | 0x5e | 0x9c | 0xda]))
}

fn walk_bagrep(
    data: &[u8],
    start: usize,
    depth: usize,
    work: &WorkBudget,
    seen_children: &mut usize,
    stats: &mut BagRepStats,
) -> Option<usize> {
    if depth >= MAX_BAGREP_DEPTH || !work.charge() {
        stats.capped = true;
        return None;
    }
    let header_start = find_bagrep_marker(data, start, start.checked_add(8)?)?;
    let has_sphere = View::u32_be_at(data, header_start.checked_add(3)?)?;
    let vis_byte = *data.get(header_start.checked_add(34)?)?;
    let reserved_b0 = *data.get(header_start.checked_add(35)?)?;
    let (child_count, mut cursor) = match reserved_b0 {
        0x00 => {
            let count = View::u32_le_at(data, header_start.checked_add(38)?)?;
            (count, header_start.checked_add(BAGREP_SHORT_HEADER_LEN)?)
        }
        0x01 => {
            let scan = header_start.checked_add(38)?;
            let term = find_extended_terminator(data, scan)?;
            let count_at = term.checked_add(3)?;
            let count = View::u32_le_at(data, count_at)?;
            (count, count_at.checked_add(4)?)
        }
        _ => return None,
    };

    stats.bagrep_nodes = stats.bagrep_nodes.checked_add(1)?;
    if vis_byte == 0 {
        stats.hidden_nodes = stats.hidden_nodes.checked_add(1)?;
    } else {
        stats.visible_nodes = stats.visible_nodes.checked_add(1)?;
    }
    if has_sphere != 0 {
        stats.sphere_flagged_nodes = stats.sphere_flagged_nodes.checked_add(1)?;
    }

    let count = index_from_u32(child_count);
    for _ in 0..count {
        if *seen_children >= MAX_BAGREP_CHILDREN || !work.charge() {
            stats.capped = true;
            return None;
        }
        *seen_children = seen_children.checked_add(1)?;
        if data.get(cursor) == Some(&0x01)
            && data
                .get(cursor.checked_add(1)?)
                .is_some_and(|lead| is_lead(*lead))
            && data
                .get(cursor.checked_add(2)?)
                .is_some_and(|op| is_opcode(*op))
        {
            cursor = cursor.checked_add(1)?;
        }
        let lead = *data.get(cursor)?;
        if !is_lead(lead) {
            return None;
        }
        let opcode = *data.get(cursor.checked_add(1)?)?;
        match opcode {
            0x62 => {
                cursor = walk_bagrep(
                    data,
                    cursor.checked_add(2)?,
                    depth.checked_add(1)?,
                    work,
                    seen_children,
                    stats,
                )?;
            }
            0x95 | 0x73 => {
                let end = rep_span_end(data, cursor)?;
                if opcode == 0x95 {
                    stats.rep3d_spans = stats.rep3d_spans.checked_add(1)?;
                } else {
                    stats.auxiliary_spans = stats.auxiliary_spans.checked_add(1)?;
                }
                cursor = end;
            }
            0x64 | 0x78 => {
                let end = aux_span_end(data, cursor)?;
                stats.auxiliary_spans = stats.auxiliary_spans.checked_add(1)?;
                cursor = end;
            }
            _ => return None,
        }
    }
    Some(cursor)
}

fn find_bagrep_marker(data: &[u8], start: usize, limit: usize) -> Option<usize> {
    let end = limit.min(data.len());
    let mut at = start;
    while let Some(tri_end) = at.checked_add(3) {
        if tri_end > end {
            break;
        }
        let tri = data.get(at..tri_end)?;
        if tri == BAGREP_MARKER_FD || tri == BAGREP_MARKER_FF {
            return Some(at);
        }
        at = at.checked_add(1)?;
    }
    None
}

fn find_extended_terminator(data: &[u8], start: usize) -> Option<usize> {
    let mut at = start;
    while let Some(tri_end) = at.checked_add(3) {
        if tri_end > data.len() {
            break;
        }
        let tri = data.get(at..tri_end)?;
        if tri == [0x01, 0x00, 0xff] || tri == [0x02, 0x00, 0xff] {
            return Some(at);
        }
        at = at.checked_add(1)?;
    }
    None
}

fn is_lead(byte: u8) -> bool {
    matches!(byte, 0x00 | 0x01 | 0x02 | 0x03 | 0x04 | 0x07)
}

fn is_opcode(byte: u8) -> bool {
    matches!(byte, 0x62 | 0x95 | 0x73 | 0x64 | 0x78)
}

fn rep_span_end(data: &[u8], cursor: usize) -> Option<usize> {
    let len_byte = *data.get(cursor.checked_add(2)?)?;
    if len_byte == 0xff {
        let length = index_from_u32(View::u32_le_at(data, cursor.checked_add(3)?)?);
        let mut rend = cursor.checked_add(3)?.checked_add(length)?;
        if rend == 0 || rend > data.len() {
            return None;
        }
        if data.get(rend.checked_sub(1)?) == Some(&0xff) {
            rend = rend.checked_add(4)?;
        }
        (rend <= data.len()).then_some(rend)
    } else {
        let rend = cursor.checked_add(3)?.checked_add(usize::from(len_byte))?;
        (rend <= data.len()).then_some(rend)
    }
}

fn aux_span_end(data: &[u8], cursor: usize) -> Option<usize> {
    if data.get(cursor.checked_add(2)?) != Some(&0xff) {
        return None;
    }
    let raw_len = View::u32_le_at(data, cursor.checked_add(3)?)?;
    let abs_len = if raw_len >= 0x8000_0000 {
        let delta = 0x1_0000_0000_u64.checked_sub(u64::from(raw_len))?;
        u32::try_from(delta).ok()?
    } else {
        raw_len
    };
    let rend = cursor
        .checked_add(1)?
        .checked_add(index_from_u32(abs_len))?;
    (rend <= data.len()).then_some(rend)
}
