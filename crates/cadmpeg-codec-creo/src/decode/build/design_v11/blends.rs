// SPDX-License-Identifier: Apache-2.0
//! Input edges and stored constant sizes of rounds and chamfers, settled on
//! the feature records before coverage and the design read them.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::BTreeMap;

use cadmpeg_core::CodecError;
use cadmpeg_ir::design::ids::FeatureId;
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::report::loss::LossNote;

use crate::container::{expanded_section_for, section_region, ContainerScan};
use crate::decode::analytic::planes::placed_planes;
use crate::decode::operation::{Chamfer, Edges, Faces, Operation, Round};
use crate::decode::source_carriers::SourceUnitCarriers;
use crate::feature::contours::ReplacedEdges;
use crate::feature::dimensions::{self, ChamferDimensionSize, RoundDimensionRadius};
use crate::identity::numbered_identity;
use crate::loss::CreoLossCode;

use super::names::FEATURE;

mod chamfer;

use chamfer::ReferenceSide;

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

type EdgeSources = (Option<Vec<u32>>, Option<ReplacedEdges>);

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
    ir: &CadIr,
    carriers: &mut SourceUnitCarriers,
) -> Result<Vec<LossNote>, CodecError> {
    let mut losses = Vec::new();
    let order = carriers
        .features()
        .iter()
        .enumerate()
        .map(|(index, record)| (record.id.clone(), index))
        .collect::<Order>();
    let mut pairs = Vec::new();
    for (index, record) in carriers.features_mut().iter_mut().enumerate() {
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
            Operation::Chamfer(Chamfer { edges, size, .. }) => {
                settle_edges(scan, &order, &record.id, &mut losses, id, edges);
                match dimensions::chamfer_size(&scan.features.dimensions, id) {
                    ChamferDimensionSize::Ambiguous => *size = None,
                    ChamferDimensionSize::Constant(_) if size.is_some() => {
                        losses.push(CreoLossCode::FeatureChamferDistanceAssumed.note(format!(
                            "Chamfer {} reads its equal stored distances as setbacks on both faces; the dimension scheme is unread", record.id
                        )).with_entity(record.id.as_str()));
                    }
                    ChamferDimensionSize::Distances(..)
                    | ChamferDimensionSize::DistanceAngle(..) => pairs.push(index),
                    ChamferDimensionSize::Constant(_) | ChamferDimensionSize::NotPresent => {}
                }
                if size.is_none() {
                    losses.push(unresolved_size(&record.id));
                }
            }
            _ => {}
        }
    }
    settle_references(scan, ir, carriers, &pairs, &mut losses)?;
    Ok(losses)
}

/// Finds the side of the first stored value of each two-value chamfer.
fn settle_references(
    scan: &ContainerScan<'_>,
    ir: &CadIr,
    carriers: &mut SourceUnitCarriers,
    pairs: &[usize],
    losses: &mut Vec<LossNote>,
) -> Result<(), CodecError> {
    if pairs.is_empty() {
        return Ok(());
    }
    let local_planes = placed_planes(scan)?;
    for index in pairs {
        let Some(record) = carriers.features().get(*index) else {
            continue;
        };
        let (Operation::Chamfer(chamfer), Some(id)) = (
            &record.operation,
            numbered_identity(record.id.as_str(), FEATURE),
        ) else {
            continue;
        };
        if chamfer.size.is_none() {
            continue;
        }
        let stored = dimensions::chamfer_size(&scan.features.dimensions, id);
        let boundaries = stored_edges(scan, id)
            .and_then(|(_, boundaries)| boundaries)
            .unwrap_or_default();
        let side = chamfer::Finished {
            scan,
            ir,
            carriers,
            local_planes: &local_planes,
        }
        .reference_side(id, &chamfer.edges, &boundaries, stored);
        let Some(record) = carriers.features_mut().get_mut(*index) else {
            continue;
        };
        let Operation::Chamfer(chamfer) = &mut record.operation else {
            continue;
        };
        let holder = &record.id;
        let note = match side {
            ReferenceSide::Faces(faces) => {
                chamfer.reference = faces;
                CreoLossCode::FeatureChamferReferenceInferred.note(format!(
                    "Chamfer {holder} assumes that its first stored distance lies on the faces where the finished planes have the stored values; no stored field names the side"
                ))
            }
            ReferenceSide::Unread => {
                chamfer.reference = Faces::Unread;
                CreoLossCode::FeatureChamferReferenceUnread.note(format!(
                    "Chamfer {holder} keeps its two stored values in stored order; the faces that carry the first value are unread"
                ))
            }
            ReferenceSide::Contradicted => {
                chamfer.size = None;
                unresolved_size(holder)
            }
        };
        losses.push(note.with_entity(holder.as_str()));
    }
    Ok(())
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
                .is_some_and(|boundaries| stored.iter().any(|edge| !boundaries.contains_key(edge)))
            {
                losses.push(CreoLossCode::FeatureBlendEdgesConflict.note(format!(
                    "Blend {holder} stored edge_refs {stored:?} contradict its before/after face boundaries; the stored input references take precedence"
                )).with_entity(holder.as_str()));
            }
            stored
        }
        (None, Some(boundaries)) if !boundaries.is_empty() => boundaries.into_keys().collect(),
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
