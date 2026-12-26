// SPDX-License-Identifier: Apache-2.0
//! `Extrude` scope projection.

use super::unique_feature_match;
use crate::design::face_resolve::extrude_profile_group_roots;
use crate::design::face_resolve::resolved_extrude_profile_face_group;
use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_f3d_native::ids::native_stream;
use cadmpeg_f3d_native::records::feature::scope::DesignParameterScope;
use cadmpeg_f3d_native::records::sketch_placement::DesignSketchPlacement;
use cadmpeg_f3d_native::records::topology::construction::DesignConstructionOperandGroup;
use cadmpeg_f3d_native::records::topology::extrude_selection::DesignOperandRole;
use cadmpeg_f3d_native::records::topology::face::DesignFaceOperand;

pub(crate) fn extrude_profile(
    ctx: &DecodeContext<'_>,
    scope: &DesignParameterScope,
    construction_groups: &[DesignConstructionOperandGroup],
    face_operands: &[DesignFaceOperand],
    placements: &[DesignSketchPlacement],
) -> Result<Option<crate::design::profiles::ProfileRef>, CodecError> {
    use crate::design::profiles::{PlanarProfileRef, ProfileRef};

    let scope_groups = construction_groups
        .iter()
        .filter(|group| {
            native_stream(&group.id) == native_stream(&scope.id)
                && group.scope_record_index == scope.record_index
        })
        .collect::<Vec<_>>();
    let profile_groups = or_none!(extrude_profile_group_roots(
        ctx,
        scope,
        construction_groups
    )?);
    let prologue = or_none!(scope.extrude_prologue());
    let native_profiles = scope.extrude_native_profiles();
    let shared_profile = native_profiles
        .filter(|profiles| {
            crate::design::decode::operands::sketch_profiles::composable_sketch_profiles(profiles)
        })
        .and_then(<[_]>::first);
    Ok(Some(
        if native_profiles.is_some() && shared_profile.is_none() {
            ProfileRef::Planar(PlanarProfileRef::Native(scope.id.clone()))
        } else if let Some(profile) = shared_profile {
            match placements.iter().find(|placement| {
                native_stream(&placement.id) == native_stream(&scope.id)
                    && placement.entity_id == profile.entity_id
            }) {
                Some(placement) => ProfileRef::Planar(PlanarProfileRef::Sketch(
                    crate::record_ids::neutral_sketch_id(placement),
                )),
                None => ProfileRef::Planar(PlanarProfileRef::Native(scope.id.clone())),
            }
        } else if !prologue.solid_operation()
            && scope.extrude_profile().is_none()
            && profile_groups.is_empty()
        {
            let group = or_none!(unique_feature_match(scope_groups.iter().copied().filter(
                |group| {
                    group.role() == DesignOperandRole::ROLE_0X43
                        && !group.members().is_empty()
                        && usize::try_from(group.scope_reference_ordinal)
                            .ok()
                            .and_then(|ordinal| scope.reference_members().values().nth(ordinal))
                            == Some(&group.record_index)
                }
            )));
            ProfileRef::Planar(PlanarProfileRef::Native(group.id.clone()))
        } else {
            match scope.extrude_profile() {
                Some(profile) => {
                    match placements.iter().find(|placement| {
                        native_stream(&placement.id) == native_stream(&scope.id)
                            && placement.entity_id == profile.entity_id
                    }) {
                        Some(placement) => ProfileRef::Planar(PlanarProfileRef::Sketch(
                            crate::record_ids::neutral_sketch_id(placement),
                        )),
                        None => ProfileRef::Planar(PlanarProfileRef::Native(scope.id.clone())),
                    }
                }
                None => {
                    let [first, rest @ ..] = profile_groups.as_slice() else {
                        return Ok(None);
                    };
                    if rest.is_empty() {
                        let faces = resolved_extrude_profile_face_group(
                            ctx,
                            scope,
                            first,
                            construction_groups,
                            face_operands,
                        )?;
                        ProfileRef::Planar(
                            faces.unwrap_or_else(|| PlanarProfileRef::Native(first.id.clone())),
                        )
                    } else {
                        let mut state = None;
                        let mut slots = Vec::new();
                        let mut native = Vec::new();
                        for group in &profile_groups {
                            match resolved_extrude_profile_face_group(
                                ctx,
                                scope,
                                group,
                                construction_groups,
                                face_operands,
                            )? {
                                Some(PlanarProfileRef::HistoricalFaces {
                                    state_id,
                                    slots: selected,
                                    native: groups,
                                }) if *state.get_or_insert(state_id) == state_id => {
                                    for slot in selected {
                                        if !slots.contains(&slot) {
                                            slots.push(slot);
                                        }
                                    }
                                    native.extend(groups);
                                }
                                _ => {
                                    slots.clear();
                                    break;
                                }
                            }
                        }
                        ProfileRef::Planar(
                            state
                                .and_then(|state| {
                                    PlanarProfileRef::historical_faces(state, slots, native).ok()
                                })
                                .unwrap_or_else(|| PlanarProfileRef::Native(scope.id.clone())),
                        )
                    }
                }
            }
        },
    ))
}
