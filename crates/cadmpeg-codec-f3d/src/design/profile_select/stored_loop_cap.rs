// SPDX-License-Identifier: Apache-2.0
//! Resolve a typed curve-loop selection through its certified Extrude transition.

use super::{
    cap_regions, own_rings, profile_curve_selection_candidates,
    region_outline::boundaries_agree,
    transition_check::{covers, same_area},
    EntitySelectionPathResolution, ScopedExtrudeProfileResolution,
};
use crate::design::extrude_travel::ExtrudeTravel;
use crate::design::geometry::ring_assumptions::RingAssumptions;
use crate::design::profiles::{PlanarProfileRef, SketchProfileRegion};
use crate::design::sketches::Sketch;
use crate::loss::F3dLossCode;
use cadmpeg_core::CodecError;
use cadmpeg_f3d_native::ids::native_stream;
use cadmpeg_f3d_native::records::feature::extrude::DesignExtrudeOperation;
use cadmpeg_f3d_native::records::topology::construction::DesignConstructionOperandGroup;
use cadmpeg_ir::design::ids::SketchEntityId;

pub(super) fn resolve(
    group: &DesignConstructionOperandGroup,
    resolution: &EntitySelectionPathResolution<'_>,
    scoped: ScopedExtrudeProfileResolution<'_>,
    states: (i64, i64),
    sweep: &ExtrudeTravel,
) -> Result<Option<(PlanarProfileRef, Vec<F3dLossCode>)>, CodecError> {
    let Some(stream) = native_stream(&group.id) else {
        return Ok(None);
    };
    let compact = resolution.profile_curves.iter().any(|selection| {
        native_stream(&selection.id) == Some(stream)
            && selection.scope_record_index == group.scope_record_index
            && selection.group_record_index == group.record_index
            && selection.compact_references()
    });
    let Some((sketch, curves)) =
        profile_curve_selection_candidates(group, stream, resolution, compact, false)
    else {
        return Ok(None);
    };
    let Some(source) = resolution
        .sketches
        .iter()
        .find(|source| source.id == sketch)
    else {
        return Ok(None);
    };
    if let Some((certified, mut losses)) =
        certified_regions_bounded_by(source, &curves, scoped, states, sweep)?
    {
        let (profile, assumed) = with_closed_parts(
            certified,
            sweep.operation,
            group,
            resolution,
            source,
            scoped,
        )?;
        if assumed {
            losses.push(F3dLossCode::FeatureProfileTransitionRegionAssumed);
        }
        return Ok(Some((profile, losses)));
    }
    let mut selections = resolution.profile_curves.iter().filter(|selection| {
        native_stream(&selection.id) == Some(stream)
            && selection.scope_record_index == group.scope_record_index
            && selection.group_record_index == group.record_index
    });
    let Some(selection) = selections.next() else {
        return Ok(None);
    };
    if selections.next().is_some() {
        return Ok(None);
    }
    let [stored] = selection.groups.as_slice() else {
        return Ok(None);
    };
    let [ring] = stored.region.as_slice() else {
        return Ok(None);
    };
    if !ring.outer
        || !stored.further.is_empty()
        || ring.entries.iter().any(|entry| {
            let [flag, ordinal, count] = entry.entry_fields;
            flag > 1 || ordinal == 0 || ordinal > count
        })
    {
        return Ok(None);
    }
    let named: Vec<SketchEntityId> = curves.iter().flatten().cloned().collect();
    Ok(
        cap_regions::joined::candidate(source, scoped, states, sweep, &named)?
            .map(|profile| (profile, Vec::new())),
    )
}

/// Adds each stored part that closes with its stored pieces and overlaps no
/// region of `certified`. The flag tells whether a part was added, or differs
/// from the regions that it overlaps, or cannot be compared. The cap of a new
/// body shows the complete profile and is not compared.
fn with_closed_parts(
    certified: PlanarProfileRef,
    operation: DesignExtrudeOperation,
    group: &DesignConstructionOperandGroup,
    path: &EntitySelectionPathResolution<'_>,
    sketch: &Sketch,
    scoped: ScopedExtrudeProfileResolution<'_>,
) -> Result<(PlanarProfileRef, bool), CodecError> {
    let PlanarProfileRef::SketchRegions { regions, .. } = &certified else {
        return Ok((certified, false));
    };
    if operation == DesignExtrudeOperation::NewBody {
        return Ok((certified, false));
    }
    let work = scoped.profile_work.with_isolated_flags();
    let isolated = ScopedExtrudeProfileResolution {
        profile_work: &work,
        ..scoped
    };
    let closed = own_rings::closed_regions(group, path, sketch, isolated)?;
    scoped.profile_work.note_skips_of(&work);
    let shown = regions.as_slice().len();
    let mut regions = regions.as_slice().to_vec();
    let mut unsettled = work.skipped();
    for part in closed {
        let own = std::slice::from_ref(&part);
        let mut inside = Vec::new();
        for region in &regions {
            match covers(own, region, sketch, scoped)? {
                Some(true) => inside.push(region.clone()),
                Some(false) => {}
                None => unsettled = true,
            }
        }
        if !inside.is_empty() {
            unsettled |=
                !(boundaries_agree(&inside, own) || same_area(&inside, own, sketch, scoped));
            continue;
        }
        match covers(&regions, &part, sketch, scoped)? {
            Some(true) => {}
            Some(false) => regions.push(part),
            None => unsettled = true,
        }
    }
    if regions.len() == shown {
        return Ok((certified, unsettled));
    }
    Ok(PlanarProfileRef::sketch_regions(sketch.id.clone(), regions)
        .map_or((certified, true), |joined| (joined, true)))
}

pub(super) fn resolve_stale(
    group: &DesignConstructionOperandGroup,
    resolution: &EntitySelectionPathResolution<'_>,
    scoped: ScopedExtrudeProfileResolution<'_>,
    states: (i64, i64),
    sweep: &ExtrudeTravel,
) -> Result<Option<(PlanarProfileRef, Vec<F3dLossCode>)>, CodecError> {
    let Some(stream) = native_stream(&group.id) else {
        return Ok(None);
    };
    let [member] = group.members() else {
        return Ok(None);
    };
    let mut selections = resolution.profile_curves.iter().filter(|selection| {
        native_stream(&selection.id) == Some(stream)
            && selection.scope_record_index == group.scope_record_index
            && selection.group_record_index == group.record_index
    });
    let Some(selection) = selections.next() else {
        return Ok(None);
    };
    if selections.next().is_some()
        || selection.record_index != member.value
        || selection.compact_references()
    {
        return Ok(None);
    }
    let [stored] = selection.groups.as_slice() else {
        return Ok(None);
    };
    if !stored.further.is_empty() {
        return Ok(None);
    }
    let Some((sketch, entries)) =
        super::profile_curve_selection_candidates(group, stream, resolution, false, true)
    else {
        return Ok(None);
    };
    if !entries.iter().any(Vec::is_empty) || entries.iter().any(|ids| ids.len() > 1) {
        return Ok(None);
    }
    let Some(sketch) = resolution
        .sketches
        .iter()
        .find(|source| source.id == sketch)
    else {
        return Ok(None);
    };
    let mut rings = Vec::new();
    let mut entries = entries.into_iter();
    let mut named = Vec::new();
    for ring in &stored.region {
        let mut members = Vec::new();
        for entry in &ring.entries {
            let [direction @ (0 | 1), _, _] = entry.entry_fields else {
                return Ok(None);
            };
            let Some(ids) = entries.next() else {
                return Ok(None);
            };
            if let Some(entity) = ids.into_iter().next() {
                if named.contains(&entity) {
                    return Ok(None);
                }
                named.push(entity.clone());
                members.push(crate::design::sketches::SketchEntityUse {
                    entity,
                    reversed: direction == 1,
                });
            }
        }
        if members.is_empty() {
            return Ok(None);
        }
        rings.push(members);
    }
    if entries.next().is_some() {
        return Ok(None);
    }
    let entities = resolution
        .sketch_entities
        .iter()
        .filter(|entity| entity.sketch == sketch.id && named.contains(entity.id()))
        .cloned()
        .collect::<Vec<_>>();
    let work = crate::design::geometry::ProfileGeometryWork::new();
    let Some(initial) = crate::design::geometry::arrangement_regions_matching_member_rings(
        sketch,
        &entities,
        &rings,
        &std::collections::HashSet::new(),
        scoped.linear_tolerance,
        &work,
        scoped.ctx,
    )?
    else {
        return Ok(None);
    };
    if !initial.identity_unique
        || initial.assumptions != RingAssumptions::NONE
        || work.assumed_flags().into_iter().any(|assumed| assumed)
        || !super::region_outline::rings_are_boundaries(&stored.region, &rings, &initial.regions)
    {
        return Ok(None);
    }
    let curves = named
        .into_iter()
        .map(|entity| vec![entity])
        .collect::<Vec<_>>();
    let Some((candidate, mut losses)) =
        certified_regions_bounded_by(sketch, &curves, scoped, states, sweep)?
    else {
        return Ok(None);
    };
    let PlanarProfileRef::SketchRegions { regions, .. } = &candidate else {
        return Ok(None);
    };
    if !super::region_outline::boundaries_agree(&initial.regions, regions) {
        return Ok(None);
    }
    losses.push(F3dLossCode::FeatureProfileRegionIdentitiesStale);
    Ok(Some((candidate, losses)))
}

pub(super) fn certified_regions_bounded_by(
    sketch: &Sketch,
    curves: &[Vec<SketchEntityId>],
    scoped: ScopedExtrudeProfileResolution<'_>,
    states: (i64, i64),
    sweep: &ExtrudeTravel,
) -> Result<Option<(PlanarProfileRef, Vec<F3dLossCode>)>, CodecError> {
    let candidate = match sweep.operation {
        DesignExtrudeOperation::Cut => {
            cap_regions::compact::removed_candidate(sketch, scoped, states, sweep)?
        }
        _ => cap_regions::compact::added_candidate(sketch, scoped, states, sweep)?,
    };
    let Some(candidate) = candidate else {
        return Ok(None);
    };
    let PlanarProfileRef::SketchRegions { regions, .. } = &candidate else {
        return Ok(None);
    };
    if !cap_regions::overlap::regions_are_disjoint(
        regions,
        scoped.entities,
        scoped.linear_tolerance,
        scoped.profile_work,
        scoped.ctx,
    )? {
        return Ok(None);
    }
    Ok(stored_entry_losses(regions, curves, scoped)?.map(|losses| (candidate, losses)))
}

fn stored_entry_losses(
    regions: &[SketchProfileRegion],
    curves: &[Vec<SketchEntityId>],
    scoped: ScopedExtrudeProfileResolution<'_>,
) -> Result<Option<Vec<F3dLossCode>>, CodecError> {
    let mut coincident_boundary = false;
    let mut partial_entry = false;
    for pieces in curves {
        partial_entry |=
            pieces.len() > 1 || pieces.iter().any(|curve| !bounds_region(regions, curve));
        if pieces.iter().any(|curve| bounds_region(regions, curve)) {
            continue;
        }
        let entities = pieces
            .iter()
            .filter_map(|curve| scoped.entities.iter().find(|entity| entity.id() == curve))
            .collect::<Vec<_>>();
        let overlaps = entities.iter().any(|entity| {
            regions
                .iter()
                .flat_map(SketchProfileRegion::trimmed_uses)
                .any(|use_| {
                    crate::design::geometry::curve_overlaps_boundary_use(
                        entity,
                        use_,
                        scoped.entities,
                        scoped.linear_tolerance,
                        Some(scoped.profile_work),
                    )
                })
        });
        if overlaps {
            coincident_boundary = true;
            continue;
        }
        let mut enters = false;
        for entity in &entities {
            if cap_regions::overlap::curve_enters_region_interior(
                entity,
                regions,
                scoped.entities,
                scoped.linear_tolerance,
                scoped.profile_work,
                scoped.ctx,
            )? {
                enters = true;
                break;
            }
        }
        if !enters {
            return Ok(None);
        }
    }
    let mut losses = Vec::new();
    if partial_entry {
        losses.push(F3dLossCode::FeatureProfilePartialEntryAssumed);
    }
    if coincident_boundary {
        losses.push(F3dLossCode::FeatureProfileCoincidentBoundaryAssumed);
    }
    Ok(Some(losses))
}

fn bounds_region(regions: &[SketchProfileRegion], curve: &SketchEntityId) -> bool {
    regions
        .iter()
        .flat_map(SketchProfileRegion::trimmed_uses)
        .any(|use_| use_.entity == *curve)
}

#[cfg(test)]
mod tests;
