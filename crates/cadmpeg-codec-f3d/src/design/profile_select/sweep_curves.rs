// SPDX-License-Identifier: Apache-2.0
//! The profile of a Sweep whose profile group holds curve selections.

use super::{
    loft_curve_selections, native_group_profile, own_ring_group_profile,
    resolve_profile_curve_arrangement_regions_indexed, resolve_profile_curve_regions_indexed,
    selection_owner, unresolved_group_reason, ArrangementReading, BoundSketchSelections,
    EntitySelectionPathResolution, ScopedExtrudeProfileResolution, SketchProfileResolution,
};
use crate::design::feature_project::sweep_loft::sweep_section_groups;
use crate::design::profiles::ProfileRef;
use crate::design::sketch_curves::SketchCurveIndex;
use crate::loss::F3dLossCode;
use cadmpeg_core::CodecError;
use cadmpeg_f3d_native::ids::native_stream;
use cadmpeg_f3d_native::records::feature::scope::{DesignFeatureKind, DesignParameterScope};
use cadmpeg_f3d_native::records::feature::scope_layout::sole;
use cadmpeg_f3d_native::records::topology::construction::DesignConstructionOperandGroup;
use std::cell::RefCell;

/// Add the regions of each Sweep whose one profile group holds only curve
/// selections to the sections of `bound`, or a loss that names the
/// Sweep where they bound no region.
pub(super) fn bind(
    scopes: &[DesignParameterScope],
    groups: &[DesignConstructionOperandGroup],
    resolution: &SketchProfileResolution<'_>,
    scoped: ScopedExtrudeProfileResolution<'_>,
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
        let carrier = scope.sweep_profile().map(|profile| profile.record_index);
        let Some(group) = sole(sweep_section_groups(&owned, carrier)) else {
            continue;
        };
        let held = scope.sweep_profile().or(group.sketch_profile.as_ref());
        if held.is_some_and(|operand| group.holds_only(operand.record_index))
            || loft_curve_selections(group, resolution.paths.profile_curves).is_none()
        {
            continue;
        }
        let feature = crate::record_ids::neutral_feature_id(scope);
        let coincident = RefCell::new(Vec::new());
        let selection = scoped
            .profile_work
            .open_selection(selection_owner(Some(scope), group), &coincident);
        let mut selected = stated_regions(group, &resolution.paths, &curves, scoped)?;
        drop(selection);
        bound.losses.extend(coincident.into_inner());
        if selected.is_none() {
            if let Some((own, assumed)) =
                own_ring_group_profile(group, None, &feature, &resolution.paths, scoped)?
            {
                bound.losses.extend(assumed);
                selected = Some(ProfileRef::Planar(own));
            }
        }
        let Some(selected) = selected else {
            let native = ProfileRef::Planar(native_group_profile(group, None, resolution));
            if let Some(reason) = unresolved_group_reason(scope, &native, None, resolution) {
                bound.losses.push(
                    F3dLossCode::FeatureProfileRegionUnresolved
                        .note(format!("Feature {feature} keeps its profile as {reason}."))
                        .with_entity(feature.as_str()),
                );
            }
            continue;
        };
        bound.loft_sections.insert(
            (stream.to_owned(), scope.record_index, group.record_index),
            selected,
        );
    }
    Ok(())
}

/// The regions that the curve selections of `group` state without an assumed
/// reading of their flags.
fn stated_regions(
    group: &DesignConstructionOperandGroup,
    paths: &EntitySelectionPathResolution<'_>,
    curves: &SketchCurveIndex<'_>,
    scoped: ScopedExtrudeProfileResolution<'_>,
) -> Result<Option<ProfileRef>, CodecError> {
    if let Some(selected) = resolve_profile_curve_regions_indexed(group, paths, curves) {
        return Ok(Some(selected));
    }
    resolve_profile_curve_arrangement_regions_indexed(
        group,
        paths,
        curves,
        scoped,
        ArrangementReading {
            allow_assumptions: false,
            unions: true,
        },
    )
}
