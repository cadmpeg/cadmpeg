// SPDX-License-Identifier: Apache-2.0
//! The profile of a Sweep whose sketch-profile operand names a spatial Sketch.

use super::{
    find_by_sketch_id, forms_one_chain, loft_spatial_section, section_owner,
    unresolved_spatial_section, BoundSketchSelections, SketchProfileResolution,
};
use crate::design::profiles::ProfileRef;
use crate::design::sketch_curves::SketchCurveIndex;
use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_f3d_native::ids::native_stream;
use cadmpeg_f3d_native::records::feature::scope::{DesignFeatureKind, DesignParameterScope};
use cadmpeg_f3d_native::records::sketch_placement::DesignSketchPlacement;
use cadmpeg_f3d_native::records::topology::construction::DesignConstructionOperandGroup;
use cadmpeg_f3d_native::records::topology::extrude_selection::DesignOperandRole;

/// Add the section of each Sweep profile group whose one member is a
/// sketch-profile operand in a spatial Sketch to the sections of `bound`. A
/// section that states no single boundary is a native pick within its Sketch,
/// with a loss.
pub(super) fn bind(
    ctx: &DecodeContext<'_>,
    scopes: &[DesignParameterScope],
    groups: &[DesignConstructionOperandGroup],
    resolution: &SketchProfileResolution<'_>,
    bound: &mut BoundSketchSelections,
) -> Result<(), CodecError> {
    let curves = SketchCurveIndex::new(resolution.paths.curve_identities);
    for scope in scopes
        .iter()
        .filter(|scope| scope.kind() == DesignFeatureKind::Sweep)
    {
        let Some(stream) = native_stream(&scope.id) else {
            continue;
        };
        let owned = groups
            .iter()
            .filter(|group| {
                native_stream(&group.id) == Some(stream)
                    && group.scope_record_index == scope.record_index
            })
            .collect::<Vec<_>>();
        // The profile of a guide-surface Sweep is the group beside the one that
        // holds the sketch-profile record.
        if owned
            .iter()
            .any(|group| group.role() == DesignOperandRole::FACES)
        {
            continue;
        }
        for group in owned
            .into_iter()
            .filter(|group| group.role() == DesignOperandRole::PROFILE)
        {
            let Some(operand) = scope
                .sweep_profile()
                .into_iter()
                .chain(group.sketch_profile.as_ref())
                .find(|operand| group.holds_only(operand.record_index))
            else {
                continue;
            };
            let Some(placement) = DesignSketchPlacement::sole_of_sketch(
                resolution.paths.placements,
                stream,
                &operand.entity_id,
            ) else {
                continue;
            };
            let id = crate::record_ids::neutral_spatial_sketch_id(placement);
            let Some(sketch) = find_by_sketch_id(resolution.paths.spatial_sketches, id.as_str())
            else {
                continue;
            };
            let section = match loft_spatial_section(
                stream,
                group,
                placement,
                Some(operand),
                None,
                sketch,
                (resolution, &curves),
            ) {
                Ok(section) => forms_one_chain(section, resolution, ctx)?,
                Err(reason) => Err(reason),
            };
            let selected = match section {
                Ok(selected) => selected,
                Err(reason) => {
                    bound.losses.push(unresolved_spatial_section(
                        &section_owner(scopes, stream, group),
                        &id,
                        &reason,
                    ));
                    let Ok(native) =
                        ProfileRef::spatial_sketch_selection(id, vec![group.id.clone()])
                    else {
                        continue;
                    };
                    native
                }
            };
            bound.loft_sections.insert(
                (stream.to_owned(), scope.record_index, group.record_index),
                selected,
            );
        }
    }
    Ok(())
}
