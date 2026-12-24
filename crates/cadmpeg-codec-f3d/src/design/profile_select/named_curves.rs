// SPDX-License-Identifier: Apache-2.0
//! The curves that a profile selection names.

use super::{
    native_stream, profile_curve_selection_names, sketch_profile_member_entity,
    SketchProfileResolution,
};
use crate::design::sketch_curves::{CurveName, SketchCurveIndex};
use crate::records::topology::construction::DesignConstructionOperandGroup;
use cadmpeg_ir::design::ids::{SketchEntityId, SketchId};

/// The sketch that `group` selects a profile in, and the curves of that sketch
/// that the selection names, also where they bound no region.
pub(crate) fn named_curves(
    group: &DesignConstructionOperandGroup,
    resolution: &SketchProfileResolution<'_>,
) -> Option<(SketchId, Vec<SketchEntityId>)> {
    let stream = native_stream(&group.id)?;
    let listed =
        profile_curve_selection_names(group, stream, &resolution.path_resolution(), true, true);
    if let Some((sketch, entries)) = listed {
        return Some((sketch, entries.into_iter().flatten().collect()));
    }
    let Some(operand) = group.sketch_profile.as_ref() else {
        return entity_selection_curves(group, stream, resolution);
    };
    let mut placements = resolution.placements.iter().filter(|placement| {
        native_stream(&placement.id) == Some(stream) && placement.entity_id == operand.entity_id
    });
    let id = crate::record_ids::neutral_sketch_id(placements.next()?);
    if placements.next().is_some() {
        return None;
    }
    let sketch = resolution.sketches.iter().find(|sketch| sketch.id == id)?;
    let owner = u32::try_from(operand.entity_id.suffix()).ok()?;
    let curves = operand
        .planar_region_selection()
        .into_iter()
        .flat_map(|selection| &selection.regions)
        .flat_map(|region| &region.members)
        .filter_map(|member| {
            sketch_profile_member_entity(
                stream,
                owner,
                member,
                sketch,
                resolution.curve_identities,
                resolution.sketch_entities,
            )
            .cloned()
        })
        .collect();
    Some((id, curves))
}

/// The sketch that the nested entity selections of `group` name, and the
/// curves that they name in it, also where a curve bounds several profile
/// loops.
fn entity_selection_curves(
    group: &DesignConstructionOperandGroup,
    stream: &str,
    resolution: &SketchProfileResolution<'_>,
) -> Option<(SketchId, Vec<SketchEntityId>)> {
    let names = resolution
        .entity_selection_operands
        .iter()
        .filter(|operand| {
            native_stream(&operand.id) == Some(stream)
                && operand.scope_record_index == group.scope_record_index
                && operand.group_record_index == group.record_index
                && operand.secondary().is_some()
                && operand.sketch_point().is_none()
        })
        .map(|operand| CurveName::of_selection(stream, operand))
        .collect::<Option<Vec<_>>>()?;
    let owner = names.first()?.owner;
    if names.iter().any(|name| name.owner != owner) {
        return None;
    }
    let mut placements = resolution.placements.iter().filter(|placement| {
        native_stream(&placement.id) == Some(stream)
            && placement.entity_id.suffix() == u64::from(owner)
    });
    let id = crate::record_ids::neutral_sketch_id(placements.next()?);
    if placements.next().is_some() {
        return None;
    }
    let index = SketchCurveIndex::new(resolution.curve_identities);
    let curves = resolution
        .curve_identities
        .iter()
        .filter(|curve| names.iter().any(|name| name.names(curve)))
        .map(|curve| index.entity_id(&id, curve))
        .collect();
    Some((id, curves))
}
