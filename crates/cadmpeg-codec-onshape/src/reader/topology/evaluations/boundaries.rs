// SPDX-License-Identifier: Apache-2.0
use cadmpeg_core::json;
use cadmpeg_ir::ids::EdgeId;
use serde_json::Value;
use std::collections::BTreeSet;

use super::{add, id, optional_rows, text};
use crate::loss::OnshapeLossCode;

pub(super) fn face_loops(
    face: &Value,
    topology: &mut cadmpeg_ir::document::Topology,
    edges: &BTreeSet<String>,
    report: &mut crate::reader::Report,
    assumed: &mut BTreeSet<OnshapeLossCode>,
) -> Result<Value, String> {
    let native = text(face, "id")?;
    let mut loops = Vec::new();
    let mut outer = Vec::new();
    let mut classified = true;
    let mut partial = face.get("loops").and_then(Value::as_array).is_none();
    for (index, row) in optional_rows(face, "loops")?.iter().enumerate() {
        let coedges = optional_rows(row, "coedges")?;
        let usable = !coedges.is_empty()
            && coedges.iter().all(|coedge| {
                coedge.get("orientation").and_then(Value::as_bool).is_some()
                    && coedge
                        .get("edgeId")
                        .and_then(Value::as_str)
                        .is_some_and(|edge| edges.contains(&id("edge", edge)))
            });
        if !usable {
            partial = true;
            continue;
        }
        let loop_native = format!("{native}/{index}");
        let loop_id = id("loop", &loop_native);
        let mut members = Vec::new();
        for (index, coedge) in coedges.iter().enumerate() {
            let coedge_id = id("coedge", &format!("{loop_native}/{index}"));
            add(
                &mut topology.coedges,
                json!({
                "id":coedge_id,"owner_loop":loop_id,
                "edge":id("edge", text(coedge,"edgeId")?),
                "radial_next":coedge_id,
                "sense":if coedge["orientation"] == false { "reversed" } else { "forward" },
                "pcurves":[]
                }),
            )?;
            members.push(coedge_id);
        }
        assumed.insert(OnshapeLossCode::EvaluationCoedgeSenseAssumed);
        add(
            &mut topology.loops,
            json!({"id":loop_id,"face":id("face",native),
            "boundary":{"kind":"ring","coedges":members,"vertex_uses":[]}}),
        )?;
        match row.get("isOuter").and_then(Value::as_bool) {
            Some(true) => outer.push(loop_id.clone()),
            Some(false) => {}
            None => classified = false,
        }
        loops.push(loop_id);
    }
    if loops.is_empty() {
        partial = true;
    }
    if partial {
        report.push_coded(native, OnshapeLossCode::EvaluationBoundaryPartial,
            "rollback face boundary is incomplete; exporter must store nonempty ordered coedges with edgeId and orientation, and each referenced edge with its carrier and end vertices or end points");
    }
    if classified && outer.len() == 1 {
        let inner: Vec<_> = loops.into_iter().filter(|lp| lp != &outer[0]).collect();
        Ok(
            json!({"kind":if partial {"partial_classified"} else {"classified"},
            "outer":outer[0],"inner":inner}),
        )
    } else {
        Ok(json!({"kind":if partial {"partial_unspecified"} else {"unspecified"},"loops":loops}))
    }
}

/// Links the coedges of each edge, and leaves the edges they use out of the
/// wire edges of the shells.
pub(super) fn radial_rings(topology: &mut cadmpeg_ir::document::Topology) {
    let used: BTreeSet<&EdgeId> = topology.coedges.iter().map(|coedge| &coedge.edge).collect();
    for shell in &mut topology.shells {
        shell.members.retain(|member| match member {
            cadmpeg_ir::topology::ShellMember::WireEdge { id } => !used.contains(id),
            _ => true,
        });
    }
    cadmpeg_ir::topology::radial_rings::link(&mut topology.coedges);
}
