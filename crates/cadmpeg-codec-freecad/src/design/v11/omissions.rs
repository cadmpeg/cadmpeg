// SPDX-License-Identifier: Apache-2.0
//! Facts read from a document that its design state does not state.

use std::collections::{HashMap, HashSet};

use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::names::TopoName;
use cadmpeg_ir::design::refs::{EntityRef, Evaluated, Member, Position};
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::report::loss::LossNote;

use super::sketches::StoredSketches;
use crate::design::feature::ReadFeature;
use crate::loss::FreecadLossCode;

/// Charge the read output bodies and derived profile chains that the design
/// does not state. This uses the records read from the document, rather than
/// creating the omitted model arenas to discover the losses at write time.
pub(crate) fn charge(
    ir: &CadIr,
    features: &[ReadFeature],
    sketches: &StoredSketches,
    losses: &mut Vec<LossNote>,
) {
    let mut produced = HashSet::new();
    for (entity, entry) in ir.design.names.entries() {
        if let (EntityRef::Body(body), Some(TopoName::Generated { feature, .. })) =
            (entity, &entry.name)
        {
            produced.insert((body.as_str(), feature.as_str()));
        }
    }
    for evaluation in &ir.design.evaluations {
        if let (Evaluated::State(Position::After(Member::Feature(feature))), Some(content)) =
            (&evaluation.of, &evaluation.content)
        {
            for body in &content.delta.records.bodies {
                produced.insert((body.id.as_str(), feature.as_str()));
            }
        }
    }
    for scope in &ir.design.scopes {
        for state in &scope.current {
            if let Position::After(Member::Feature(feature)) = &state.at {
                for body in &state.bodies {
                    produced.insert((body.as_str(), feature.as_str()));
                }
            }
        }
    }
    let stated = ir
        .design
        .features
        .iter()
        .map(|feature| (&feature.id, feature))
        .collect::<HashMap<_, _>>();
    let available = ir
        .geometry
        .bodies
        .iter()
        .map(|body| &body.id)
        .collect::<HashSet<_>>();
    for read in features {
        let Some(feature) = stated.get(&read.id) else {
            continue;
        };
        let stored = match &feature.definition.operation {
            FeatureOperation::Stored { bodies, .. } => bodies.as_deref().unwrap_or_default(),
            _ => &[],
        };
        let missing = read
            .outputs
            .iter()
            .filter(|body| {
                available.contains(body)
                    && !stored.contains(body)
                    && !produced.contains(&(body.as_str(), read.id.as_str()))
            })
            .map(ToString::to_string)
            .collect::<Vec<_>>();
        if !missing.is_empty() {
            losses.push(FreecadLossCode::FeatureOutputNotStated.note(format!(
                "Feature {} names output bodies {} that no design state identifies as its results.",
                read.id,
                missing.join(", ")
            )));
        }
    }
    for sketch in &sketches.sketches {
        if sketch.entities.iter().any(|entity| !entity.construction) {
            losses.push(FreecadLossCode::SketchProfileChainsNotStated.note(format!(
                "Sketch {} has profile chains derived from its curves that the design does not state; the source curves and constraints remain.",
                sketch.id
            )));
        }
    }
}
