// SPDX-License-Identifier: Apache-2.0
//! `SceneGraph` stream classification, nested `V5_CFV2` inventory, and
//! `A3 FF` `BagRep`/`3DRep` scene-tree walk (`catia.md` §3.6).

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]
#![cfg_attr(not(test), deny(clippy::disallowed_methods))]
#![cfg_attr(not(test), deny(clippy::indexing_slicing))]

use cadmpeg_cgr::directory::{parse_directory, OUTER_MAGIC};
use cadmpeg_cgr::tree::{self, Tree};
use cadmpeg_core::decode::WorkBudget;
use cadmpeg_ir::report::loss::LossNote;

use crate::dialect::CgrDialect;
use crate::loss::CgrLossCode;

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
    pub(crate) rep3d_spans: usize,
    pub(crate) auxiliary_spans: usize,
    pub(crate) capped: bool,
    pub(crate) complete: bool,
}

impl BagRepStats {
    fn of(walked: &Tree) -> Self {
        let rep3d_spans = walked
            .spans
            .iter()
            .filter(|span| span.opcode == tree::MESH_SPAN)
            .count();
        let mut visible_nodes = 0_usize;
        if let Some(left) = walked.nodes.checked_sub(walked.hidden_nodes) {
            visible_nodes = left;
        }
        let mut auxiliary_spans = 0_usize;
        if let Some(left) = walked.spans.len().checked_sub(rep3d_spans) {
            auxiliary_spans = left;
        }
        Self {
            bagrep_nodes: walked.nodes,
            visible_nodes,
            hidden_nodes: walked.hidden_nodes,
            rep3d_spans,
            auxiliary_spans,
            capped: walked.capped,
            complete: walked.stopped.is_none() && !walked.capped,
        }
    }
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
        if let Some(dir) = parse_directory(bytes, 0, work, &mut ignored) {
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

    if bytes.len() >= 20 && bytes.get(0..2) == Some(&[0xa3, 0xff]) {
        if let Some(root) = tree::root_offset(bytes) {
            let stats = BagRepStats::of(&tree::walk(bytes, root, work));
            if stats.capped {
                losses.push(
                    CgrLossCode::BodyScanCapped
                        .note("scene tree inside SceneGraph reached its scan bound"),
                );
            }
            return SceneGraphInfo {
                byte_len: bytes.len(),
                kind: SceneGraphKind::BagRep(stats),
            };
        }
    }

    let preview_len = bytes.len().min(OPAQUE_HEADER_PREVIEW_BYTES);
    let header_hex = cadmpeg_core::text::lower_hex(bytes.get(..preview_len).unwrap_or(&[]));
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
