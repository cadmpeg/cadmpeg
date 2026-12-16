// SPDX-License-Identifier: Apache-2.0
//! Read facts that the design does not state.

use std::collections::{BTreeSet, HashMap, HashSet};

use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::names::TopoName;
use cadmpeg_ir::design::refs::{EntityRef, Evaluated, Member, Position};
use cadmpeg_ir::ids::BodyId;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::CadIr;

use crate::feature::history_bodies::{HeldBody, Role};
use crate::feature::result::FeatureResult;
use crate::loss::InventorLossCode;

use super::Reads;

/// Report read output bodies that no design record states.
pub(crate) fn charge(
    ir: &CadIr,
    reads: Reads<'_>,
    results: &[FeatureResult],
    bodies: &HashMap<String, BodyId>,
    held_bodies: &[HeldBody],
    losses: &mut Vec<LossNote>,
) {
    let mut produced = HashSet::new();
    for (entity, entry) in ir.design.names.entries() {
        if let (EntityRef::Body(body), Some(TopoName::Generated { feature, .. })) =
            (entity, &entry.name)
        {
            produced.insert((body.as_str().to_owned(), feature.as_str().to_owned()));
        }
    }
    for evaluation in &ir.design.evaluations {
        if let (Evaluated::State(Position::After(Member::Feature(feature))), Some(content)) =
            (&evaluation.of, &evaluation.content)
        {
            for body in &content.delta.records.bodies {
                produced.insert((body.id.as_str().to_owned(), feature.as_str().to_owned()));
            }
            if held_bodies
                .iter()
                .any(|body| matches!(body.role, Role::Result | Role::LinkedResult) && &body.feature == feature)
            {
                let Ok(state) = ir.resolved_evaluation_state(
                    &evaluation.id,
                    &cadmpeg_core::decode::ResourceLimits::default(),
                ) else {
                    continue;
                };
                for body in &state.records().bodies {
                    produced.insert((body.id.as_str().to_owned(), feature.as_str().to_owned()));
                }
            }
        }
    }
    for scope in &ir.design.scopes {
        for state in &scope.current {
            if let Position::After(Member::Feature(feature)) = &state.at {
                for body in &state.bodies {
                    produced.insert((body.as_str().to_owned(), feature.as_str().to_owned()));
                }
            }
        }
    }
    let features = ir
        .design
        .features
        .iter()
        .map(|feature| (&feature.id, feature))
        .collect::<HashMap<_, _>>();
    let properties = ir
        .native
        .namespace("inventor")
        .and_then(|namespace| namespace.arenas().get("pm_dc_feature_properties"))
        .into_iter()
        .flatten()
        .map(cadmpeg_ir::native::NativeRecord::id)
        .collect::<HashSet<_>>();
    let mut picked = HashSet::new();
    for (node, operation) in reads.nodes.stated() {
        let Some(feature) = features.get(&node.id) else {
            continue;
        };
        if matches!(
            feature.definition.operation,
            FeatureOperation::Native { .. } | FeatureOperation::Unresolved { .. }
        ) {
            continue;
        }
        for selection in operation.edges() {
            if let crate::feature::operation::operands::EdgeRead::Generated { edges, .. } =
                selection
            {
                for edge in edges {
                    picked.insert((edge.feature.as_str(), edge.local_id.as_str()));
                }
            }
        }
    }
    for result in results {
        if !features.contains_key(&result.output_of) {
            continue;
        }
        let missing_members = result
            .bodies
            .iter()
            .any(|body| !properties.contains(body.as_str()))
            || result
                .edges
                .iter()
                .any(|edge| !picked.contains(&(result.output_of.as_str(), edge.as_str())));
        let missing_record = !properties.contains(result.native_ref.as_str());
        if missing_members || missing_record {
            let mut fields = Vec::new();
            if missing_members {
                fields.push("members");
            }
            if missing_record {
                fields.push("native reference");
            }
            losses.push(InventorLossCode::FeatureOutputNotStated.note(format!(
                "Feature {} has result {} in native record {} that design and native feature properties do not state.",
                result.output_of, fields.join(" and "), result.native_ref
            )));
        }
    }
    let unique = cadmpeg_core::decode::unique_index(
        results.iter().map(|result| (&result.output_of, result)),
    );
    for node in reads.nodes.nodes {
        let id = &node.id;
        let Some(result) = unique.get(id).copied().flatten() else {
            continue;
        };
        let Some(feature) = features.get(id) else {
            continue;
        };
        let stored = match &feature.definition.operation {
            FeatureOperation::Stored { bodies, .. } => bodies.as_deref().unwrap_or_default(),
            _ => &[],
        };
        let missing = result
            .bodies
            .iter()
            .filter_map(|wrapper| bodies.get(wrapper.as_str()))
            .filter(|body| {
                !stored.contains(body)
                    && !produced.contains(&(body.as_str().to_owned(), id.as_str().to_owned()))
            })
            .map(ToString::to_string)
            .collect::<BTreeSet<_>>();
        if !missing.is_empty() {
            losses.push(InventorLossCode::FeatureOutputNotStated.note(format!(
                "Feature {id} names output bodies {} that no design state identifies as its results.",
                missing.into_iter().collect::<Vec<_>>().join(", ")
            )));
        }
    }
}

/// Report read records for which a non-part document has no design record.
pub(crate) fn charge_unprojected(ir: &CadIr, reads: Reads<'_>, losses: &mut Vec<LossNote>) {
    let parameters = ir
        .design
        .parameters
        .iter()
        .map(|record| &record.id)
        .collect::<HashSet<_>>();
    let sketches = ir
        .design
        .sketches
        .iter()
        .map(|record| &record.id)
        .collect::<HashSet<_>>();
    let features = ir
        .design
        .features
        .iter()
        .map(|record| &record.id)
        .collect::<HashSet<_>>();
    for parameter in reads.parameters {
        if !parameters.contains(&parameter.id) {
            losses.push(InventorLossCode::DesignRecordsNotStated.note(format!(
                "Parameter {} was read from a non-part document but has no design record.",
                parameter.id
            )));
        }
    }
    for sketch in reads
        .sketches
        .sketches
        .iter()
        .chain(&reads.sketches.partial_sketches)
    {
        if !sketches.contains(&sketch.id) {
            losses.push(InventorLossCode::DesignRecordsNotStated.note(format!(
                "Sketch {} and its entities and constraints were read from a non-part document but have no design sketch.", sketch.id
            )));
        }
    }
    for feature in reads.nodes.nodes {
        if !features.contains(&feature.id) {
            losses.push(InventorLossCode::DesignRecordsNotStated.note(format!(
                "History feature {} was read from a non-part document but has no design feature.",
                feature.id
            )));
        }
    }
}

#[cfg(test)]
mod tests;
