// SPDX-License-Identifier: Apache-2.0
//! Read the Sketch-profile operands of an Extrude over several Sketches from
//! their stored rings.

use super::ellipse_rings::stated_regions;
use super::own_rings::{resolve_operand, Coincident};
use super::{absent_curves, EntitySelectionPathResolution, ScopedExtrudeProfileResolution};
use crate::design::decode::operands::sketch_profiles::separate_sketch_profiles;
use crate::design::geometry::profile_notes::ProfileNotes;
use crate::design::geometry::ProfileGeometryWork;
use crate::design::profiles::{PlanarProfileRef, SketchProfileRegion};
use crate::loss::F3dLossCode;
use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_f3d_native::ids::native_stream;
use cadmpeg_f3d_native::records::feature::scope::DesignParameterScope;
use cadmpeg_f3d_native::records::sketch_placement::DesignSketchPlacement;
use cadmpeg_f3d_native::records::topology::sketch_profile::DesignSketchProfileOperand;
use cadmpeg_ir::report::loss::LossNote;
use std::collections::HashMap;

/// The profiles of the operands, each by its stream and record.
pub(crate) type OperandProfiles = HashMap<(String, u32), PlanarProfileRef>;

/// Adds to `profiles` each operand on one of several Sketches whose rings are
/// no whole Sketch loops, and returns the losses of these readings.
pub(crate) fn read(
    scopes: &[DesignParameterScope],
    paths: &EntitySelectionPathResolution<'_>,
    [linear_tolerance, angular_tolerance]: [f64; 2],
    work: &ProfileGeometryWork,
    ctx: &DecodeContext<'_>,
    profiles: &mut OperandProfiles,
) -> Result<Vec<LossNote>, CodecError> {
    let mut losses = Vec::new();
    for scope in scopes {
        let Some((stream, operands)) = native_stream(&scope.id).zip(
            scope
                .extrude_native_profiles()
                .filter(|operands| separate_sketch_profiles(operands)),
        ) else {
            continue;
        };
        let feature = crate::record_ids::neutral_feature_id(scope);
        for operand in operands {
            let key = (stream.to_owned(), operand.record_index);
            if profiles.contains_key(&key) || is_stated(stream, operand, paths, linear_tolerance) {
                continue;
            }
            let own = work.with_isolated_flags();
            let resolution = ScopedExtrudeProfileResolution {
                entities: paths.sketch_entities,
                spatial_entities: paths.spatial_sketch_entities,
                histories: &[],
                linear_tolerance,
                angular_tolerance,
                profile_work: &own,
                ctx,
            };
            let profile = resolve_operand(stream, operand, paths, resolution, Coincident::Assumed)?
                .filter(|profile| runs_whole_pieces(profile, paths, resolution));
            let (profile, reading) = match profile {
                Some(profile) => (Some(profile), None),
                None => absent_curves::from_operand_rings(stream, operand, paths, resolution)?
                    .filter(|stale| runs_whole_pieces(&stale.selected, paths, resolution))
                    .map(|stale| (stale.selected, stale.reading))
                    .unzip(),
            };
            close(work, &own, &scope.id, profile.is_some());
            let Some(profile) = profile else {
                continue;
            };
            if let Some(reading) = reading {
                losses.push(F3dLossCode::FeatureProfileRegionIdentitiesStale.note(format!(
                    "Feature {feature} takes the area of its Sketch-profile operand {} from its stored rings {reading}.",
                    operand.record_index
                )).with_entity(feature.as_str()));
            }
            if own.assumed().holds(ProfileNotes::COINCIDENT) {
                losses.push(F3dLossCode::FeatureProfileCoincidentDirectionAssumed.note(format!(
                    "Feature {feature} reads its Sketch-profile operand {} from rings that name several curves along one edge; one of these curves runs as its flag states, and the flags of the others are not used (DR-124).",
                    operand.record_index
                )).with_entity(feature.as_str()));
            }
            profiles.insert(key, profile);
        }
    }
    Ok(losses)
}

/// Adds the reading `own` of an operand of `scope` to `work` as one selection:
/// what it skipped, and what it assumes when it states a profile. The direction
/// of coincident curves has a loss that names the operand.
pub(super) fn close(
    work: &ProfileGeometryWork,
    own: &ProfileGeometryWork,
    scope: &str,
    states_a_profile: bool,
) {
    let before = work.counts();
    work.note_skips_of(own);
    let assumed = own.assumed().without(ProfileNotes::COINCIDENT);
    work.note(assumed.when(states_a_profile));
    work.finish_selection();
    work.name_counted(scope, before);
}

/// Whether whole loops of its Sketch state the regions of `operand`.
fn is_stated(
    stream: &str,
    operand: &DesignSketchProfileOperand,
    paths: &EntitySelectionPathResolution<'_>,
    tolerance: f64,
) -> bool {
    DesignSketchPlacement::sole_of_suffix(paths.placements, stream, operand.entity_id.suffix())
        .map(crate::record_ids::neutral_sketch_id)
        .and_then(|id| paths.sketches.iter().find(|sketch| sketch.id == id))
        .is_some_and(|sketch| {
            stated_regions(
                stream,
                operand,
                sketch,
                paths.curve_identities,
                paths.sketch_entities,
                tolerance,
            )
            .is_some()
        })
}

/// Whether each boundary of `profile` runs whole pieces of the curves of its
/// complete Sketch.
fn runs_whole_pieces(
    profile: &PlanarProfileRef,
    paths: &EntitySelectionPathResolution<'_>,
    resolution: ScopedExtrudeProfileResolution<'_>,
) -> bool {
    let PlanarProfileRef::SketchRegions { sketch, regions } = profile else {
        return false;
    };
    let Some(sketch) = paths.sketches.iter().find(|held| held.id == *sketch) else {
        return false;
    };
    regions.iter().all(|region| match region {
        SketchProfileRegion::Trimmed {
            outer_boundary,
            hole_boundaries,
        } => resolution
            .profile_work
            .trimmed_sketch_region(
                sketch,
                resolution.entities,
                outer_boundary,
                hole_boundaries,
                resolution.linear_tolerance,
            )
            .is_some(),
        SketchProfileRegion::Loops { .. } => true,
    })
}
