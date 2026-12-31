// SPDX-License-Identifier: Apache-2.0
//! Solid bodies whose faces do not close. A Manifold Solid B-Rep (Type 186)
//! states closed shells only, in which two faces meet at each edge, so such a
//! body is written as a sheet body with all its faces.

use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_core::text::NamedCount;
use cadmpeg_ir::ids::{BodyId, EdgeId};
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::topology::edge_balance::SenseUses;
use cadmpeg_ir::topology::owners::loops_from_faces;
use cadmpeg_ir::topology::{BodyKind, Edge};
use cadmpeg_ir::CadIr;

use crate::loss::IgesLossCode;

const NAMED_EDGES: usize = 3;

/// `ir` with each solid body that has an edge of one use, or of more than two,
/// restated as a sheet body, and a `writer.solid-open` note per restated body.
/// An edge without a curve is a point or has no form in IGES at all, so it does
/// not open a solid.
pub(super) fn as_sheets(ir: Cow<'_, CadIr>) -> (Cow<'_, CadIr>, Vec<LossNote>) {
    let geometry = &ir.geometry;
    let solids = (geometry.bodies.iter())
        .filter(|body| body.kind == BodyKind::Solid)
        .map(|body| &body.id)
        .collect::<BTreeSet<_>>();
    if solids.is_empty() {
        return (ir, Vec::new());
    }
    let curved = (geometry.edges.iter())
        .filter(|edge| edge.curve().is_some())
        .map(|edge: &Edge| &edge.id)
        .collect::<BTreeSet<_>>();
    let faces = geometry.body_owners().of_faces(&geometry.faces);
    let bodies = loops_from_faces(&faces, &geometry.loops);
    let mut uses = BTreeMap::<(&BodyId, &EdgeId), usize>::new();
    for coedge in &geometry.coedges {
        if let Some(body) = bodies.get(&coedge.owner_loop) {
            if solids.contains(*body) && curved.contains(&coedge.edge) {
                *uses.entry((*body, &coedge.edge)).or_default() += 1;
            }
        }
    }
    let mut open = BTreeMap::<BodyId, BTreeSet<&EdgeId>>::new();
    for ((body, edge), count) in uses {
        if !SenseUses::twice(count) {
            open.entry(body.clone()).or_default().insert(edge);
        }
    }
    let losses = (open.iter())
        .map(|(body, edges)| {
            IgesLossCode::WriterSolidOpen.note(format!(
                "solid body {body} is written as a sheet body: its faces do not meet in pairs at edge {}",
                NamedCount::showing(NAMED_EDGES).with(edges)
            ))
        })
        .collect::<Vec<_>>();
    if losses.is_empty() {
        return (ir, losses);
    }
    let open = open.into_keys().collect::<BTreeSet<_>>();
    let mut ir = ir.into_owned();
    for body in &mut ir.geometry.bodies {
        if open.contains(&body.id) {
            body.kind = BodyKind::Sheet;
        }
    }
    (Cow::Owned(ir), losses)
}

#[cfg(test)]
mod tests;
