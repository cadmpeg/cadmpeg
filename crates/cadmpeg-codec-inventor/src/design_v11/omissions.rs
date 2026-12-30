// SPDX-License-Identifier: Apache-2.0
//! Read facts that the design does not state.

use std::collections::{BTreeSet, HashMap, HashSet};

use cadmpeg_asm::brep::records::BodyNativeKey;
use cadmpeg_core::decode::ResourceLimits;
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::ids::FeatureId;
use cadmpeg_ir::design::refs::Position;
use cadmpeg_ir::ids::BodyId;
use cadmpeg_ir::native::NativeToken;
use cadmpeg_ir::queries::outputs::unstated_outputs;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::CadIr;

use crate::feature::history_bodies::{HeldBody, Role};
use crate::feature::history_states::{Binding, FeatureHistoryState};
use crate::feature::result::FeatureResult;
use crate::loss::InventorLossCode;

use super::Reads;

#[derive(Copy, Clone)]
pub(crate) struct ResultKeys<'a> {
    pub(crate) history: &'a [FeatureHistoryState],
    pub(crate) body_keys: &'a [BodyNativeKey],
    pub(crate) sole_part_key: Option<u64>,
}

fn stated_result_keys<'a>(ir: &'a CadIr, history: &[FeatureHistoryState]) -> HashMap<&'a str, u64> {
    let mut rows: HashMap<&str, Vec<Option<u64>>> = HashMap::new();
    for row in history {
        if row.binding != Binding::Bound {
            continue;
        }
        rows.entry(row.feature.as_str())
            .or_default()
            .push(row.result_key.and_then(|key| u64::try_from(key).ok()));
    }
    let mut stated = HashMap::new();
    for feature in &ir.design.features {
        let Some(native) = feature.native_ref.as_ref() else {
            continue;
        };
        let Some(keys) = rows.get(native.as_str()) else {
            continue;
        };
        let Some(key) = keys.iter().flatten().next().copied() else {
            continue;
        };
        if keys.iter().all(|candidate| *candidate == Some(key)) {
            stated.insert(feature.id.as_str(), key);
        }
    }
    stated
}

fn sole_asm_keys(body_keys: &[BodyNativeKey]) -> HashMap<&str, u64> {
    let mut grouped: HashMap<&str, BTreeSet<u64>> = HashMap::new();
    for record in body_keys {
        if let Some(key) = record.asm_body_key {
            grouped.entry(record.body.as_str()).or_default().insert(key);
        }
    }
    grouped
        .into_iter()
        .filter_map(|(body, keys)| {
            let mut keys = keys.into_iter();
            let key = keys.next()?;
            keys.next().is_none().then_some((body, key))
        })
        .collect()
}

pub(crate) fn charge(
    (limits, token): (&ResourceLimits, NativeToken),
    ir: &CadIr,
    reads: Reads<'_>,
    (results, bodies): (&[FeatureResult], &HashMap<String, BodyId>),
    held_bodies: &[HeldBody],
    keys: ResultKeys<'_>,
    losses: &mut Vec<LossNote>,
) {
    let outputs = ir.design.stated_outputs();
    let mut results_held = HashSet::new();
    let holds_result = |feature: &FeatureId| {
        held_bodies.iter().any(|body| {
            matches!(body.role, Role::Result | Role::LinkedResult) && &body.feature == feature
        })
    };
    ir.evaluation_resolver().resolve_each(
        limits,
        |evaluation| {
            let after = evaluation.of.state().and_then(Position::feature);
            after.is_some_and(holds_result)
        },
        |index, result| {
            let after = ir.design.evaluations[index].of.state();
            if let (Ok(state), Some(feature)) = (result, after.and_then(Position::feature)) {
                for body in &state.records().bodies {
                    results_held.insert((body.id.clone(), feature.clone()));
                }
            }
        },
    );
    let stated = stated_result_keys(ir, keys.history);
    let sole_keys = sole_asm_keys(keys.body_keys);
    let features = ir
        .design
        .features
        .iter()
        .map(|feature| (&feature.id, feature))
        .collect::<HashMap<_, _>>();
    let properties = ir
        .native
        .own(token)
        .and_then(|namespace| {
            namespace
                .arenas()
                .get(crate::validate::arena::PM_DC_FEATURE_PROPERTIES)
        })
        .into_iter()
        .flatten()
        .map(cadmpeg_ir::native::NativeRecord::id)
        .collect::<HashSet<_>>();
    let body_records = ir
        .native
        .own(token)
        .and_then(|namespace| {
            namespace
                .arenas()
                .get(crate::validate::arena::PM_DC_KERNEL_ENTITY_LINKS)
        })
        .into_iter()
        .flatten()
        .map(cadmpeg_ir::native::NativeRecord::id)
        .chain(properties.iter().copied())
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
            .any(|body| !body_records.contains(body.as_str()))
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
        if !features.contains_key(id) {
            continue;
        }
        let missing = result
            .bodies
            .iter()
            .filter_map(|wrapper| bodies.get(wrapper.as_str()))
            .filter(|body| {
                let history_key = stated.get(id.as_str());
                let body_key = sole_keys.get(body.as_str());
                let identified = history_key.is_some_and(|key| body_key == Some(key))
                    || (history_key.is_none()
                        && keys
                            .sole_part_key
                            .is_some_and(|part| body_key == Some(&part)));
                !identified
                    && !outputs.contains(&(*body, id))
                    && !results_held.contains(&((*body).clone(), id.clone()))
            })
            .collect::<BTreeSet<_>>();
        losses.extend(
            unstated_outputs(id, missing)
                .map(|text| InventorLossCode::FeatureOutputNotStated.note(text)),
        );
    }
}

pub(crate) fn charge_unprojected(
    ir: &CadIr,
    reads: Reads<'_>,
    spatial_records: &[crate::sketch::spatial::Record],
    losses: &mut Vec<LossNote>,
) {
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
    let spatial_sketches = ir
        .design
        .spatial_sketches
        .iter()
        .filter_map(|record| {
            record
                .native_ref
                .as_ref()
                .map(cadmpeg_ir::ids::Identity::as_str)
        })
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
    for spatial in spatial_records {
        let id = spatial.id();
        if !spatial_sketches.contains(id.as_str()) {
            losses.push(InventorLossCode::DesignRecordsNotStated.note(format!(
                "Spatial sketch {id} was read from a non-part document but has no design spatial sketch."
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
