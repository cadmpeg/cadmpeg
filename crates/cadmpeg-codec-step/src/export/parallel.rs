// SPDX-License-Identifier: Apache-2.0
//! Parallel-safe topology precomputation and shape-item emission dispatch.

use cadmpeg_ir::ids::ShellId;

use super::face_emit::ModelTables;
use super::{Builder, FastMap};
use crate::writer::Ref;

impl Builder<'_> {
    /// Emit all shape items in deterministic document order.
    ///
    /// Serial emission avoids upfront approximation reordering and cross-chunk
    /// buffer overhead while keeping STEP Part 21 numbering, carrier
    /// deduplication, loss ordering, and resource-limit handling exact.
    pub(super) fn emit_shape_items_parallel(&mut self, context: Ref, _workers: usize) -> Vec<Ref> {
        self.emit_shape_items_serial(context)
    }
}

pub(super) fn split_non_manifold_edges_into<'a>(tables: &mut ModelTables<'a>, shells: &[ShellId]) {
    let mut uses = FastMap::<&'a str, Vec<&'a cadmpeg_ir::topology::Coedge>>::default();
    for shell in shells {
        let Some(shell) = tables.shells.get(shell.as_str()).copied() else {
            continue;
        };
        for face in tables.children.stated_shell_faces(&shell.id) {
            for loop_id in face.loops.stated() {
                let Some(lp) = tables.loops.get(loop_id.as_str()).copied() else {
                    continue;
                };
                for coedge in lp.coedges() {
                    if let Some(coedge) = tables.coedges.get(coedge.as_str()).copied() {
                        uses.entry(coedge.edge.as_str()).or_default().push(coedge);
                    }
                }
            }
        }
    }
    for (edge, coedges) in uses {
        if coedges.len() <= 2 {
            continue;
        }
        let Some(pairs) = super::non_manifold::use_pairs(&coedges) else {
            continue;
        };
        for (occurrence, pair) in pairs.into_iter().enumerate() {
            let mut pcurves = Vec::new();
            for coedge in pair {
                tables
                    .coedge_edge_occurrences
                    .insert(coedge.id.as_str(), occurrence);
                if let Some((surface, face)) = tables.coedge_faces.get(coedge.id.as_str()) {
                    pcurves.extend(coedge.pcurves.iter().map(|pcurve| super::PcurveUse {
                        use_: pcurve,
                        coedge: coedge.id.as_str(),
                        surface,
                        face,
                    }));
                }
            }
            tables
                .edge_occurrence_pcurves
                .insert((edge, occurrence), pcurves);
        }
        tables.split_edges.insert(edge);
    }
}
