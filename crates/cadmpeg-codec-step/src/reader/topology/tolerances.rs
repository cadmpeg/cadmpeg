// SPDX-License-Identifier: Apache-2.0
//! Per-entity tolerances from the uncertainty of each representation context.

use std::collections::HashMap;

use cadmpeg_ir::identity_hash::FastBuildHasher;

use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::ids::{BodyId, EdgeId, FaceId, VertexId};
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::PositiveLength;
use cadmpeg_ir::topology::body_reach::{BodyIndex, UsedRecord};

use super::TopologyData;
use crate::loss::StepLossCode;
use crate::parse::Exchange;
use crate::reader::geometry::{
    is_representation_record, representation_context, ContextUncertainties,
};

pub(in crate::reader) fn carry_context_uncertainties(
    exchange: &Exchange,
    ir: &mut CadIr,
    uncertainties: &ContextUncertainties,
    topology: &TopologyData,
    losses: &mut Vec<LossNote>,
) {
    let mut body_bounds = Bounds::<BodyId>::default();
    for (&id, record) in exchange.records() {
        if !is_representation_record(record) {
            continue;
        }
        let Some(candidates) = representation_context(record)
            .and_then(|context| uncertainties.by_context.get(&context))
        else {
            continue;
        };
        let Some(largest) = candidates.last() else {
            continue;
        };
        let held = crate::reader::representation::items(record)
            .into_iter()
            .flatten()
            .chain(std::iter::once(id))
            .filter_map(|root| topology.body_by_root.get(&root))
            .flatten();
        for body in held {
            raise(&mut body_bounds, body.clone(), *largest);
        }
    }
    if !body_bounds.is_empty() {
        apply_body_bounds(ir, &body_bounds);
    }
    if let Some((values, unresolved)) = &uncertainties.disagreement {
        let carried = body_bounds.values().map(|v| v.get().to_bits()).collect();
        report_disagreement(ir, values, *unresolved, &carried, losses);
    }
}

type Bounds<K> = HashMap<K, PositiveLength, FastBuildHasher>;

fn raise<K: std::hash::Hash + Eq>(bounds: &mut Bounds<K>, key: K, value: PositiveLength) {
    let bound = bounds.entry(key).or_insert(value);
    if value.get() > bound.get() {
        *bound = value;
    }
}

fn apply_body_bounds(ir: &mut CadIr, body_bounds: &Bounds<BodyId>) {
    let geometry = &ir.geometry;
    let index = BodyIndex::new(geometry);
    let mut faces = Bounds::<&FaceId>::default();
    let mut edges = Bounds::<&EdgeId>::default();
    let mut vertices = Bounds::<&VertexId>::default();
    for (body, &bound) in body_bounds {
        index.walk(UsedRecord::Body(body), |record| match record {
            UsedRecord::Face(id) => {
                raise(&mut faces, id, bound);
                true
            }
            UsedRecord::Edge(id) => {
                raise(&mut edges, id, bound);
                true
            }
            UsedRecord::Vertex(id) => {
                raise(&mut vertices, id, bound);
                false
            }
            UsedRecord::Coedge(_)
            | UsedRecord::Loop(_)
            | UsedRecord::Shell(_)
            | UsedRecord::Region(_)
            | UsedRecord::Body(_) => true,
            _ => false,
        });
    }
    let faces = geometry
        .faces
        .iter()
        .map(|face| faces.get(&face.id).copied())
        .collect::<Vec<_>>();
    let edges = geometry
        .edges
        .iter()
        .map(|edge| edges.get(&edge.id).copied())
        .collect::<Vec<_>>();
    let vertices = geometry
        .vertices
        .iter()
        .map(|vertex| vertices.get(&vertex.id).copied())
        .collect::<Vec<_>>();

    let document = ir.tolerances.linear;
    let geometry = &mut ir.geometry;
    for (face, bound) in geometry.faces.iter_mut().zip(faces) {
        widen(&mut face.tolerance, bound, document);
    }
    for (edge, bound) in geometry.edges.iter_mut().zip(edges) {
        widen(&mut edge.tolerance, bound, document);
    }
    for (vertex, bound) in geometry.vertices.iter_mut().zip(vertices) {
        widen(&mut vertex.tolerance, bound, document);
    }
}

fn widen(
    tolerance: &mut Option<PositiveLength>,
    bound: Option<PositiveLength>,
    document: PositiveLength,
) {
    let Some(bound) = bound else {
        return;
    };
    if bound == document || tolerance.is_some_and(|stated| stated.get() >= bound.get()) {
        return;
    }
    *tolerance = Some(bound);
}

fn report_disagreement(
    ir: &CadIr,
    values: &[PositiveLength],
    unresolved: usize,
    carried: &std::collections::BTreeSet<u64>,
    losses: &mut Vec<LossNote>,
) {
    let uncarried = values
        .iter()
        .filter(|value| !carried.contains(&value.get().to_bits()))
        .collect::<Vec<_>>();
    if uncarried.is_empty() && unresolved == 0 {
        return;
    }
    let list = |values: &mut dyn Iterator<Item = &PositiveLength>| {
        values
            .map(|value| format!("{:?}", value.get()))
            .collect::<Vec<_>>()
            .join(", ")
    };
    let default_linear = ir.tolerances.linear.get();
    let listed = list(&mut values.iter());
    let missing = list(&mut uncarried.iter().copied());
    let message = format!(
        "GLOBAL_UNCERTAINTY_ASSIGNED_CONTEXT records give {} different linear uncertainty values in millimetres ({listed}) and {unresolved} unresolved measure(s); the linear tolerance keeps the default {default_linear:?}; {} value(s) ({missing}) reach no decoded face, edge, or vertex",
        values.len(),
        uncarried.len(),
    );
    losses.push(StepLossCode::UncertaintyLengthAmbiguous.note(message));
}
