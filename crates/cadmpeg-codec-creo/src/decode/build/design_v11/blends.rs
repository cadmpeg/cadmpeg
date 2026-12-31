// SPDX-License-Identifier: Apache-2.0
//! Input edges and stored constant sizes of rounds and chamfers, settled on
//! the feature records before coverage and the design read them.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::BTreeMap;

use cadmpeg_ir::design::ids::FeatureId;
use cadmpeg_ir::report::loss::LossNote;

use crate::container::{expanded_section_for, section_region, ContainerScan};
use crate::decode::operation::{Chamfer, Edges, Operation, Round};
use crate::decode::source_carriers::SourceUnitCarriers;
use crate::feature::dimensions::{self, RoundDimensionRadius};
use crate::identity::numbered_identity;
use crate::loss::CreoLossCode;

use super::names::FEATURE;

type Order = BTreeMap<FeatureId, usize>;

fn input_edges(
    scan: &ContainerScan<'_>,
    order: &Order,
    holder: &FeatureId,
    ids: &[u32],
) -> Option<Edges> {
    let curves = &scan.curves;
    let place = order.get(holder)?;
    let entities = ids
        .iter()
        .map(|id| {
            // The first row of a curve array is its labelled prototype.
            let labelled = curves
                .prototypes
                .iter()
                .chain(&curves.nonvisible_prototypes)
                .filter(|row| row.id == *id)
                .map(|row| row.feature_id);
            let positional = curves
                .topology_rows
                .iter()
                .chain(&curves.nonvisible_topology_rows)
                .filter(|row| row.id == *id)
                .map(|row| Some(row.feature_id));
            let generators = labelled.chain(positional);
            let generator = cadmpeg_core::decode::exactly_one(generators)??;
            let owner = FeatureId::mint(format!("{FEATURE}{generator}")).ok()?;
            (order.get(&owner)? < place).then_some((owner, *id))
        })
        .collect::<Option<Vec<_>>>()?;
    Some(Edges::Input { entities })
}

type EdgeSources = (Option<Vec<u32>>, Option<Vec<u32>>);

fn stored_edges(scan: &ContainerScan<'_>, feature: u32) -> Option<EdgeSources> {
    let rows = scan
        .features
        .rows
        .iter()
        .filter(|row| row.feature_id == feature);
    let row = cadmpeg_core::decode::exactly_one(rows)?;
    let section =
        scan.framing.sections.iter().find(|section| {
            section.name() == "AllFeatur" && section.offset() == row.stream_offset
        })?;
    let payload = match expanded_section_for(scan, section) {
        Some(expanded) => expanded.data.as_slice(),
        None => section_region(&scan.framing.data, section)?,
    };
    let stored = crate::feature::edge_refs::read(payload, &row.body);
    let start = row.body_offset.checked_sub(section.offset())?;
    let end = start.checked_add(row.body.len())?;
    let boundaries = (payload.get(start..end) == Some(&*row.body))
        .then(|| crate::feature::contours::read(payload, start..end))
        .flatten();
    Some((stored, boundaries))
}

pub(in crate::decode::build) fn settle(
    scan: &ContainerScan<'_>,
    carriers: &mut SourceUnitCarriers,
) -> Vec<LossNote> {
    let mut losses = Vec::new();
    let order = carriers
        .features()
        .iter()
        .enumerate()
        .map(|(index, record)| (record.id.clone(), index))
        .collect::<Order>();
    for record in carriers.features_mut() {
        let Some(id) = numbered_identity(record.id.as_str(), FEATURE) else {
            continue;
        };
        match &mut record.operation {
            Operation::Round(Round { edges, radius }) => {
                settle_edges(scan, &order, &record.id, &mut losses, id, edges);
                let stored = dimensions::round_radius(&scan.features.dimensions, id);
                if stored == RoundDimensionRadius::Ambiguous {
                    *radius = None;
                }
                if radius.is_none() {
                    losses.push(unresolved_size(&record.id));
                }
            }
            Operation::Chamfer(Chamfer { edges, distance }) => {
                settle_edges(scan, &order, &record.id, &mut losses, id, edges);
                match dimensions::chamfer_size(&scan.features.dimensions, id) {
                    RoundDimensionRadius::Ambiguous => *distance = None,
                    RoundDimensionRadius::Constant(_) if distance.is_some() => {
                        losses.push(CreoLossCode::FeatureChamferDistanceAssumed.note(format!(
                            "Chamfer {} reads its equal stored distances as setbacks on both faces; the dimension scheme is unread", record.id
                        )).with_entity(record.id.as_str()));
                    }
                    RoundDimensionRadius::Constant(_) | RoundDimensionRadius::NotPresent => {}
                }
                if distance.is_none() {
                    losses.push(unresolved_size(&record.id));
                }
            }
            _ => {}
        }
    }
    losses
}

fn unresolved_size(feature: &FeatureId) -> LossNote {
    CreoLossCode::FeatureBlendSizeUnresolved.note(format!(
        "Blend {feature} has conflicting, unread, or unsupported stored dimensions; its constant size is unread"
    )).with_entity(feature.as_str())
}

fn settle_edges(
    scan: &ContainerScan<'_>,
    order: &Order,
    holder: &FeatureId,
    losses: &mut Vec<LossNote>,
    id: u32,
    edges: &mut Edges,
) {
    if scan
        .features
        .legacy_rounds
        .iter()
        .any(|round| round.feature_id == id && round.edge_ids.is_some())
    {
        return;
    }
    let (stored, boundaries) = stored_edges(scan, id).unwrap_or_default();
    let inferred = stored.is_none();
    let ids = match (stored, boundaries) {
        (Some(stored), boundaries) => {
            if boundaries
                .is_some_and(|boundaries| stored.iter().any(|edge| !boundaries.contains(edge)))
            {
                losses.push(CreoLossCode::FeatureBlendEdgesConflict.note(format!(
                    "Blend {holder} stored edge_refs {stored:?} contradict its before/after face boundaries; the stored input references take precedence"
                )).with_entity(holder.as_str()));
            }
            stored
        }
        (None, Some(boundaries)) if !boundaries.is_empty() => boundaries,
        _ => {
            *edges = Edges::Unread;
            losses.push(CreoLossCode::FeatureBlendEdgesUnresolved.note(format!(
                "Blend {holder} has neither readable input references nor a complete boundary comparison that names replaced edges; its input edges are unread"
            )).with_entity(holder.as_str()));
            return;
        }
    };
    *edges = match input_edges(scan, order, holder, &ids) {
        Some(selection) => {
            if inferred {
                losses.push(CreoLossCode::FeatureBlendEdgesInferred.note(format!(
                    "Blend {holder} assumes replaced edges {ids:?} from removed boundaries on two distinct faces, no inserted use, and no new edge shared by those faces"
                )).with_entity(holder.as_str()));
            }
            selection
        }
        None => {
            losses.push(CreoLossCode::FeatureBlendEdgesUnresolved.note(format!(
                "Blend {holder} input references {ids:?} do not each resolve to one earlier topology row"
            )).with_entity(holder.as_str()));
            Edges::Unread
        }
    };
}

#[cfg(test)]
mod tests;
