// SPDX-License-Identifier: Apache-2.0
//! The curves that the stored boundary of a profile selection names.

use super::{
    native_stream, profile_curve_selection_candidates, sketch_profile_member_entity,
    SketchProfileResolution,
};
use crate::records::topology::construction::DesignConstructionOperandGroup;
use cadmpeg_ir::design::ids::{SketchEntityId, SketchId};

/// The sketch that `group` selects a profile in, and the curves of that sketch
/// that the stored boundary names, also where they bound no region.
pub(crate) fn named_curves(
    group: &DesignConstructionOperandGroup,
    resolution: &SketchProfileResolution<'_>,
) -> Option<(SketchId, Vec<SketchEntityId>)> {
    let stream = native_stream(&group.id)?;
    let listed = profile_curve_selection_candidates(
        group,
        stream,
        &resolution.path_resolution(),
        true,
        true,
    );
    if let Some((sketch, entries)) = listed {
        return Some((sketch, entries.into_iter().flatten().collect()));
    }
    let operand = group.sketch_profile.as_ref()?;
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
