// SPDX-License-Identifier: Apache-2.0
//! Input-edge references and stored constant blend sizes.

use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::ids::FeatureId;
use cadmpeg_ir::design::names::NameKind;
use cadmpeg_ir::design::ops::dressup::{ChamferSize, FilletSet, FilletSize};
use cadmpeg_ir::design::selection::{
    Anchor, MemberOrder, NativeOwner, PickTarget, Picked, Selection,
};
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::PositiveLength;

use crate::container::{expanded_section_for, section_region, ContainerScan};
use crate::feature::dimensions::{self, RoundDimensionRadius};
use crate::identity::numbered_identity;
use crate::loss::CreoLossCode;

use super::names::{Names, FEATURE};
use super::operations::selections;

fn input_edges<O: MemberOrder>(
    scan: &ContainerScan<'_>,
    holder: &FeatureId,
    ids: &[u32],
    names: &Names,
) -> Option<Selection<O>> {
    let curves = &scan.curves;
    let picks = ids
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
            let mut generators = labelled.chain(positional);
            let generator = generators.next()??;
            generators.next().is_none().then_some(())?;
            let owner = FeatureId::mint(format!("{FEATURE}{generator}")).ok()?;
            names.precedes(&owner, holder).then_some(())?;
            let mut pick = names.pick(NameKind::Edge, *id, holder);
            if matches!(pick.target, PickTarget::Native { .. }) {
                pick = Picked {
                    native: Some(super::names::native(*id)),
                    ..Picked::new(PickTarget::Native {
                        within: Some(NativeOwner::Feature(owner)),
                    })
                };
            }
            Some(pick)
        })
        .collect::<Option<Vec<_>>>()?;
    Selection::named(Anchor::Input, picks).ok()
}

type EdgeSources = (Option<Vec<u32>>, Option<Vec<u32>>);

fn stored_edges(scan: &ContainerScan<'_>, feature: u32) -> Option<EdgeSources> {
    let mut rows = scan
        .features
        .rows
        .iter()
        .filter(|row| row.feature_id == feature);
    let row = rows.next()?;
    rows.next().is_none().then_some(())?;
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

pub(super) fn project(
    scan: &ContainerScan<'_>,
    ir: &mut CadIr,
    names: &Names,
    losses: &mut Vec<LossNote>,
) {
    for feature in &mut ir.design.features {
        let Some(id) = numbered_identity(feature.id.as_str(), FEATURE) else {
            continue;
        };
        let (edges, size) = match &mut feature.definition.operation {
            FeatureOperation::Fillet(fillet) => {
                let [FilletSet::Edges { edges, section, .. }] = fillet.sets.as_mut_slice() else {
                    continue;
                };
                (edges, &mut section.size)
            }
            FeatureOperation::Chamfer(_) => {
                project_chamfer(scan, feature, names, losses, id);
                continue;
            }
            _ => continue,
        };
        project_edges(scan, &feature.id, names, losses, id, edges);
        let stored = dimensions::round_radius(&scan.features.dimensions, id);
        if stored != RoundDimensionRadius::NotPresent {
            *size = constant_size(scan, stored, &feature.id, losses)
                .map(|radius| FilletSize::Radius(Dimension::Literal(radius)));
        }
    }
}

fn project_chamfer(
    scan: &ContainerScan<'_>,
    feature: &mut cadmpeg_ir::design::feature::Feature,
    names: &Names,
    losses: &mut Vec<LossNote>,
    id: u32,
) {
    let FeatureOperation::Chamfer(chamfer) = &mut feature.definition.operation else {
        return;
    };
    let [set] = chamfer.sets.as_mut_slice() else {
        return;
    };
    project_edges(scan, &feature.id, names, losses, id, &mut set.edges);
    let stored = dimensions::chamfer_size(&scan.features.dimensions, id);
    if stored == RoundDimensionRadius::NotPresent {
        return;
    }
    set.size = constant_size(scan, stored, &feature.id, losses).map(|distance| {
        losses.push(CreoLossCode::FeatureChamferDistanceAssumed.note(format!(
            "Chamfer {} reads its equal stored distances as setbacks on both faces; the dimension scheme is unread", feature.id
        )));
        ChamferSize::Distance(Dimension::Literal(distance))
    });
}

fn constant_size(
    scan: &ContainerScan<'_>,
    stored: RoundDimensionRadius,
    feature: &FeatureId,
    losses: &mut Vec<LossNote>,
) -> Option<PositiveLength> {
    match stored {
        RoundDimensionRadius::Constant(value) => {
            let scale = scan
                .framing
                .principal_unit
                .and_then(crate::legacy::PrincipalUnitSystem::length_scale_mm)
                .map_or(1.0, cadmpeg_ir::scalar::PositiveReal::get);
            let size = PositiveLength::new(value.get() * scale);
            if size.is_none() {
                losses.push(CreoLossCode::FeatureBlendSizeUnresolved.note(format!(
                    "Blend {feature} stored size cannot be represented in millimetres"
                )));
            }
            size
        }
        RoundDimensionRadius::Ambiguous => {
            losses.push(CreoLossCode::FeatureBlendSizeUnresolved.note(format!(
                "Blend {feature} has conflicting, unread, or unsupported stored dimensions; its constant size is unread"
            )));
            None
        }
        RoundDimensionRadius::NotPresent => None,
    }
}

fn project_edges<O: MemberOrder>(
    scan: &ContainerScan<'_>,
    holder: &FeatureId,
    names: &Names,
    losses: &mut Vec<LossNote>,
    id: u32,
    edges: &mut Selection<O>,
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
                )));
            }
            stored
        }
        (None, Some(boundaries)) if !boundaries.is_empty() => boundaries,
        _ => {
            *edges = selections::unread();
            losses.push(CreoLossCode::FeatureBlendEdgesUnresolved.note(format!(
                "Blend {holder} has neither readable input references nor a complete boundary comparison that names replaced edges; its input edges are unread"
            )));
            return;
        }
    };
    *edges = match input_edges(scan, holder, &ids, names) {
        Some(selection) => {
            if inferred {
                losses.push(CreoLossCode::FeatureBlendEdgesInferred.note(format!(
                    "Blend {holder} assumes replaced edges {ids:?} from removed boundaries on two distinct faces, no inserted use, and no new edge shared by those faces"
                )));
            }
            selection
        }
        None => {
            losses.push(CreoLossCode::FeatureBlendEdgesUnresolved.note(format!(
                "Blend {holder} input references {ids:?} do not each resolve to one earlier topology row"
            )));
            selections::unread()
        }
    };
}

#[cfg(test)]
mod tests;
