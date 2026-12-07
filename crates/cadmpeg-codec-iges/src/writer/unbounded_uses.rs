// SPDX-License-Identifier: Apache-2.0
//! B-rep edge uses whose parameter curves have no stated interval.

use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::CadIr;

use super::covered_uses::referenced_pcurves;
use crate::loss::IgesLossCode;

pub(super) fn omit_unbounded_uses(ir: &CadIr) -> (Cow<'_, CadIr>, Vec<LossNote>) {
    let geometry = &ir.geometry;
    let loops = geometry
        .loops
        .iter()
        .map(|item| (&item.id, item))
        .collect::<BTreeMap<_, _>>();
    let coedges = geometry
        .coedges
        .iter()
        .map(|item| (&item.id, item))
        .collect::<BTreeMap<_, _>>();
    let pcurves = geometry
        .pcurves
        .iter()
        .map(|item| (&item.id, item))
        .collect::<BTreeMap<_, _>>();
    let mut omitted = BTreeMap::new();
    for face in &geometry.faces {
        let members = face
            .loops
            .stated()
            .filter_map(|id| loops.get(id))
            .flat_map(|item| item.coedges())
            .filter_map(|id| coedges.get(id))
            .collect::<Vec<_>>();
        let mut edge_counts = BTreeMap::new();
        for coedge in &members {
            *edge_counts.entry(&coedge.edge).or_insert(0_usize) += 1;
        }
        for coedge in members {
            if edge_counts[&coedge.edge] != 1 {
                continue;
            }
            if coedge.pcurves.iter().any(|use_| {
                pcurves
                    .get(&use_.pcurve)
                    .is_some_and(|pcurve| pcurve.parameter_range().is_none())
            }) {
                omitted.insert(coedge.id.clone(), face.id.clone());
            }
        }
    }
    if omitted.is_empty() {
        return (Cow::Borrowed(ir), Vec::new());
    }
    let mut result = ir.clone();
    let mut losses = Vec::new();
    let mut removed = BTreeSet::new();
    for coedge in &mut result.geometry.coedges {
        let Some(face) = omitted.get(&coedge.id) else {
            continue;
        };
        for use_ in coedge.pcurves.drain(..) {
            removed.insert(use_.pcurve.clone());
            losses.push(IgesLossCode::WriterPcurveOmitted.note(format!(
                "parameter curve {} of coedge {} on face {} was not written: the curve chain has no stated interval; IGES writes the model-space edge",
                use_.pcurve, coedge.id, face
            )));
        }
    }
    let referenced = referenced_pcurves(&result.geometry);
    result
        .geometry
        .pcurves
        .retain(|pcurve| !removed.contains(&pcurve.id) || referenced.contains(pcurve.id.as_str()));
    (Cow::Owned(result), losses)
}
