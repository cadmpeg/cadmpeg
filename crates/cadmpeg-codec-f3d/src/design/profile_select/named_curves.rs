// SPDX-License-Identifier: Apache-2.0
//! The curves that a profile selection names.

use super::{
    native_stream, profile_curve_selection_names_indexed, sole_member_curve_indexed,
    SketchProfileResolution,
};
use crate::design::sketch_curves::{CurveName, SketchCurveIndex};
use cadmpeg_f3d_native::history_records::fast_map::FastSet;
use cadmpeg_f3d_native::records::sketch_placement::DesignSketchPlacement;
use cadmpeg_f3d_native::records::topology::construction::DesignConstructionOperandGroup;
use cadmpeg_ir::design::ids::{SketchEntityId, SketchId};

pub(crate) fn named_curves(
    group: &DesignConstructionOperandGroup,
    resolution: &SketchProfileResolution<'_>,
) -> Option<(SketchId, Vec<SketchEntityId>)> {
    let stream = native_stream(&group.id)?;
    let index = SketchCurveIndex::with_owners_for_slice(resolution.paths.curve_identities);
    let listed =
        profile_curve_selection_names_indexed(group, stream, &resolution.paths, &index, true, true);
    if let Some((sketch, entries)) = listed {
        return Some((sketch, entries.into_iter().flatten().collect()));
    }
    let Some(operand) = group.sketch_profile.as_ref() else {
        return entity_selection_curves(group, stream, resolution, &index);
    };
    let id = crate::record_ids::neutral_sketch_id(DesignSketchPlacement::sole_of_sketch(
        resolution.paths.placements,
        stream,
        &operand.entity_id,
    )?);
    let sketch = resolution
        .paths
        .sketches
        .iter()
        .find(|sketch| sketch.id == id)?;
    let owner = u32::try_from(operand.entity_id.suffix()).ok()?;
    let curves = operand
        .planar_region_selection()
        .into_iter()
        .flat_map(|selection| &selection.regions)
        .flat_map(|region| &region.members)
        .filter_map(|member| {
            sole_member_curve_indexed(
                stream,
                owner,
                member,
                sketch,
                &index,
                resolution.paths.sketch_entities,
            )
            .map(|entity| entity.id().clone())
        })
        .collect();
    Some((id, curves))
}

fn entity_selection_curves(
    group: &DesignConstructionOperandGroup,
    stream: &str,
    resolution: &SketchProfileResolution<'_>,
    index: &SketchCurveIndex<'_>,
) -> Option<(SketchId, Vec<SketchEntityId>)> {
    let names = resolution
        .paths
        .operands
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
    let id = crate::record_ids::neutral_sketch_id(DesignSketchPlacement::sole_of_suffix(
        resolution.paths.placements,
        stream,
        owner.into(),
    )?);
    let primaries: FastSet<u64> = names.iter().map(|name| name.primary).collect();
    let curves = index
        .owner_curves(stream, owner)
        .iter()
        .copied()
        .filter(|curve| {
            let primary = curve.primary_id.get();
            primaries.contains(&primary)
                && names.iter().any(|name| {
                    name.primary == primary
                        && name
                            .secondary
                            .is_none_or(|secondary| curve.secondary_id == secondary)
                })
        })
        .map(|curve| index.entity_id(&id, curve))
        .collect();
    Some((id, curves))
}
