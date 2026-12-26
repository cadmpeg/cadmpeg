// SPDX-License-Identifier: Apache-2.0
//! Certify a compact group's initial boundary across sketch subdivisions.

use super::region_outline::{boundaries_agree, rings_are_boundaries};
use super::{
    cap_regions, profile_curve_selection_curves, stored_loop_rings, EntitySelectionPathResolution,
    ScopedExtrudeProfileResolution,
};
use crate::design::extrude_travel::ExtrudeTravel;
use crate::design::geometry::ring_assumptions::RingAssumptions;
use crate::design::profiles::PlanarProfileRef;
use cadmpeg_core::CodecError;
use cadmpeg_f3d_native::records::feature::extrude::DesignExtrudeOperation;
use cadmpeg_f3d_native::records::topology::construction::DesignConstructionOperandGroup;

pub(super) fn resolve(
    group: &DesignConstructionOperandGroup,
    resolution: &EntitySelectionPathResolution<'_>,
    scoped: ScopedExtrudeProfileResolution<'_>,
    states: (i64, i64),
    sweep: &ExtrudeTravel,
) -> Result<Option<PlanarProfileRef>, CodecError> {
    let Some(stream) = cadmpeg_f3d_native::ids::native_stream(&group.id) else {
        return Ok(None);
    };
    let mut selections = resolution.profile_curves.iter().filter(|selection| {
        cadmpeg_f3d_native::ids::native_stream(&selection.id) == Some(stream)
            && selection.scope_record_index == group.scope_record_index
            && selection.group_record_index == group.record_index
    });
    let Some(selection) = selections.next() else {
        return Ok(None);
    };
    if selections.next().is_some() || !selection.compact_references() {
        return Ok(None);
    }
    let [stored] = selection.groups.as_slice() else {
        return Ok(None);
    };
    if stored
        .region
        .iter()
        .flat_map(|ring| &ring.entries)
        .any(|entry| !matches!(entry.entry_fields, [0 | 1, 1, 1]))
    {
        return Ok(None);
    }
    let Some((sketch_id, curves)) = profile_curve_selection_curves(group, stream, resolution, true)
    else {
        return Ok(None);
    };
    let Some(sketch) = resolution
        .sketches
        .iter()
        .find(|sketch| sketch.id == sketch_id)
    else {
        return Ok(None);
    };
    let Some(count) = stored
        .region
        .iter()
        .try_fold(0usize, |count, ring| count.checked_add(ring.entries.len()))
    else {
        return Ok(None);
    };
    let Some(curves) = curves.get(..count) else {
        return Ok(None);
    };
    let Some(rings) = stored_loop_rings(&stored.region, curves) else {
        return Ok(None);
    };
    let entities = resolution
        .sketch_entities
        .iter()
        .filter(|entity| entity.sketch == sketch_id && curves.contains(entity.id()))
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
    if initial.assumptions != RingAssumptions::NONE
        || work.assumed_flags().into_iter().any(|assumed| assumed)
        || !rings_are_boundaries(&stored.region, &rings, &initial.regions)
    {
        return Ok(None);
    }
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
    Ok(boundaries_agree(&initial.regions, regions).then_some(candidate))
}
