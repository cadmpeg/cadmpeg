// SPDX-License-Identifier: Apache-2.0
//! What extrusions and revolutions select as their profiles, axes and limits.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use crate::design::geometry::{profile_nesting, ProfileGeometryWork};
use crate::design::sketches::{Sketch, SketchEntity, SketchGeometry, SpatialSketch};
use cadmpeg_core::parallelism::Schedule;
use cadmpeg_f3d_native::history_records::fast_map::FastMap;
use cadmpeg_ir::design::ops::sketch::PlanarCurve;
use std::collections::{HashMap, HashSet};

use crate::design::profiles::{
    PlanarProfileRef, ProfileRef, SketchProfileLoops, SketchProfileRegion,
};
use cadmpeg_ir::design::ids::{FeatureId, SketchId};
use cadmpeg_ir::design::selection::{BoundaryUse, SketchRegion};
use cadmpeg_ir::report::loss::LossNote;

use crate::design::decode::operands::sketch_profiles::{
    profile_flags_assumption_loss, separate_sketch_profiles,
};
use crate::design::extrude_travel::LimitGroups;
use crate::design::extrusions::Extrusion;
use crate::design::face_resolve::{body_recipe_faces, group_faces, FaceGroupMembers};
use crate::design::profile_select::ellipse_rings::stated_regions;
use crate::design::revolutions::Revolution;
use crate::design::scope_histories::ScopeHistories;
use crate::design::scope_members::{Operands, ScopeGroups};
use crate::design::trimmed_regions::TrimmedRegions;
use crate::history::extrude_target::Targets;
use crate::loss::F3dLossCode;
use cadmpeg_f3d_native::ids::native_stream;
use cadmpeg_f3d_native::records::feature::path_features::DesignRevolveTravel;
use cadmpeg_f3d_native::records::feature::scope::{DesignParameterScope, DesignScopePayload};
use cadmpeg_f3d_native::records::feature::swept_selection::{
    DesignGroupProfile, DesignProfileRegions, DesignSelectedProfile, DesignSelectedRegions,
    DesignSweptSelection,
};
use cadmpeg_f3d_native::records::sketch_geometry::SketchCurveIdentity;
use cadmpeg_f3d_native::records::sketch_placement::DesignSketchPlacement;
use cadmpeg_f3d_native::records::topology::body_recipe::DesignBodyRecipeOperand;
use cadmpeg_f3d_native::records::topology::construction::{
    DesignConstructionOperandGroup, DesignGroupEntity, DesignGroupSelection,
};
use cadmpeg_f3d_native::records::topology::extrude_selection::DesignOperandRole;
use cadmpeg_f3d_native::records::topology::face::{DesignFaceOperand, DesignFaceSourceGroup};
use cadmpeg_f3d_native::records::topology::sketch_profile::DesignSketchProfileOperand;

pub(crate) struct Sources<'a> {
    pub(crate) scopes: &'a [DesignParameterScope],
    pub(crate) scope_histories: &'a ScopeHistories,
    pub(crate) groups: &'a [DesignConstructionOperandGroup],
    pub(crate) faces: &'a [DesignFaceOperand],
    pub(crate) bodies: &'a [DesignBodyRecipeOperand],
    pub(crate) sketches: &'a [Sketch],
    pub(crate) spatial_sketches: &'a [SpatialSketch],
    pub(crate) entities: &'a [SketchEntity],
    pub(crate) trimmed: &'a TrimmedRegions,
    pub(crate) linear_tolerance: f64,
    pub(crate) work: &'a ProfileGeometryWork,
}

#[derive(Default)]
pub(crate) struct Selected {
    scopes: HashMap<String, DesignSweptSelection>,
    groups: HashMap<String, DesignGroupSelection>,
}

const PARALLEL_TRIMMED_REGIONS: usize = 4;

type PendingRegion<'a> = (&'a Sketch, &'a SketchProfileRegion);

enum StagedProfile {
    Ready(DesignSelectedProfile),
    Regions { sketch: SketchId, count: usize },
}

pub(crate) fn read<'a>(
    (extrusions, targets): (&'a [Extrusion<'a>], &Targets),
    revolutions: &'a [Revolution<'a>],
    sources: &'a Sources<'a>,
) -> Selected {
    let mut selected = Selected::default();
    let faces = Operands::of(sources.faces);
    let mut sketches = FastMap::default();
    for sketch in sources.sketches {
        sketches.entry(&sketch.id).or_insert(sketch);
    }
    let mut pending = Vec::<PendingRegion<'a>>::new();
    let mut staged = extrusions
        .len()
        .checked_add(revolutions.len())
        .map_or_else(Vec::new, Vec::with_capacity);
    let mut stage = |profile: &'a ProfileRef| match profile.planar() {
        Some(planar) => profile_staged(planar, sources, &sketches, &mut pending),
        None => spatial_profile_curves(profile, sources.spatial_sketches).map(StagedProfile::Ready),
    };
    for extrusion in extrusions {
        staged.push((
            extrusion.scope,
            stage(&extrusion.profile),
            (None, None, false),
            extrusion.inferred,
            face_pick(extrusion.profile.planar()),
        ));
    }
    for revolution in revolutions {
        let profile = revolution.profile.as_ref();
        staged.push((
            revolution.scope,
            profile.and_then(&mut stage),
            (
                revolution.axis.clone(),
                revolution.axis_sense,
                revolution.axis_stored,
            ),
            revolution.inferred,
            face_pick(profile.and_then(ProfileRef::planar)),
        ));
    }
    let resolve = |index: usize| {
        let (sketch, selected) = pending[index];
        region(sketch, sources.entities, sources.trimmed, selected)
    };
    let trimmed = pending
        .iter()
        .filter(|(_, region)| matches!(region, SketchProfileRegion::Trimmed { .. }));
    let resolved: Vec<Option<SketchRegion>> = Schedule::at_once(cadmpeg_core::parallelism())
        .when(trimmed.count() >= PARALLEL_TRIMMED_REGIONS)
        .map(pending.len(), resolve);
    let mut resolved = resolved.into_iter();
    for (scope, prof, (axis, axis_sense, axis_stored), inferred, face_pick) in staged {
        let prof = prof.and_then(|staged| match staged {
            StagedProfile::Ready(prof) => Some(prof),
            StagedProfile::Regions { sketch, count } => {
                let regions: Vec<_> = resolved.by_ref().take(count).collect();
                Some(DesignSelectedProfile::Regions(DesignSelectedRegions {
                    sketch,
                    regions: regions.into_iter().collect::<Option<_>>()?,
                }))
            }
        });
        let selection = DesignSweptSelection {
            profile: prof,
            axis,
            axis_sense,
            axis_stored,
            inferred,
        };
        selected.scope(scope, selection);
        if let Some((group, state_id, slots)) = face_pick {
            selected.faces(sources.groups, &faces, group, state_id, slots, inferred);
        }
    }
    let groups = ScopeGroups::of(sources.groups);
    let operands = (&Operands::of(sources.bodies), &faces);
    for scope in sources.scopes {
        let history_known = sources.scope_histories.of(&scope.id).is_some();
        for (group, state_id, slots, body) in limits(
            (scope, history_known),
            groups.of_scope(scope),
            targets,
            operands,
        ) {
            selected.faces(sources.groups, &faces, &group, state_id, &slots, false);
            // A limit takes one face or one body. Several faces of a body are
            // that body, not a set that the group selects beside its members.
            if body && slots.len() != 1 {
                if let Some(selection) = selected.groups.get_mut(&group) {
                    selection.member_slots.clear();
                }
            }
        }
    }
    selected
}

fn face_pick(profile: Option<&PlanarProfileRef>) -> Option<(&str, i64, &[i64])> {
    let Some(PlanarProfileRef::HistoricalFaces {
        state_id,
        slots,
        native,
    }) = profile
    else {
        return None;
    };
    let [group] = native.as_slice() else {
        return None;
    };
    Some((group, *state_id, slots.as_slice()))
}

impl Selected {
    fn scope(&mut self, scope: &DesignParameterScope, selection: DesignSweptSelection) {
        if selection.profile.is_some() || selection.axis.is_some() {
            self.scopes.insert(scope.id.clone(), selection);
        }
    }

    fn faces(
        &mut self,
        groups: &[DesignConstructionOperandGroup],
        faces: &Operands<'_, DesignFaceOperand>,
        native: &str,
        state_id: i64,
        slots: &[i64],
        inferred: bool,
    ) {
        if let Some(group) = groups.iter().find(|group| group.id == native) {
            let own = member_slots(group, faces);
            let selection = DesignGroupSelection {
                entity: DesignGroupEntity::Face,
                state_id,
                member_slots: if inferred {
                    assigned_slots(own, slots)
                } else {
                    own
                },
                slots: slots.to_vec(),
                inferred,
                member_evidence: Vec::new(),
            };
            self.groups.insert(native.to_owned(), selection);
        }
    }

    pub(crate) fn drop_faces(&mut self, drops: impl Fn(&str) -> bool) {
        self.groups.retain(|group, _| !drops(group));
    }

    pub(crate) fn state(
        mut self,
        scopes: &mut [DesignParameterScope],
        groups: &mut [DesignConstructionOperandGroup],
    ) {
        for scope in scopes {
            scope.swept_selection = self.scopes.remove(scope.id.as_str());
        }
        for group in groups {
            if let Some(selection) = self.groups.remove(group.id.as_str()) {
                group.selected = Some(selection);
            }
        }
    }
}

fn limits(
    (scope, history_known): (&DesignParameterScope, bool),
    groups: &[&DesignConstructionOperandGroup],
    targets: &Targets,
    (bodies, faces): (
        &Operands<'_, DesignBodyRecipeOperand>,
        &Operands<'_, DesignFaceOperand>,
    ),
) -> Vec<(String, i64, Vec<i64>, bool)> {
    let groups = groups.iter().copied();
    let ends = match scope.payload() {
        DesignScopePayload::Revolve(Some(stored)) => {
            let DesignRevolveTravel::ToTargets(targets) = &stored.travel else {
                return Vec::new();
            };
            let target = |group: &&DesignConstructionOperandGroup| {
                targets.side_two.is_none() && group.record_index == targets.side_one.value
            };
            groups.filter(target).collect()
        }
        _ => match scope.extrude_prologue() {
            Some(prologue) => {
                let LimitGroups { start, ends, .. } = LimitGroups::read(scope, prologue, groups);
                start.into_iter().chain(ends).collect()
            }
            None => Vec::new(),
        },
    };
    let target = targets.get(scope.id.as_str());
    let limit = |group: &DesignConstructionOperandGroup| {
        let body = group.extrude_face_role().is_none();
        let (state_id, slots) = match target {
            _ if body => body_recipe_faces(scope, history_known, group, bodies),
            Some(target) if target.group == group.id => {
                target.face.map(|(state_id, slot)| (state_id, vec![slot]))
            }
            _ => group_faces(scope, group, faces, FaceGroupMembers::Resolved),
        }?;
        Some((group.id.clone(), state_id, slots, body))
    };
    ends.into_iter().filter_map(limit).collect()
}

pub(crate) struct OperandSources<'a> {
    pub(crate) groups: &'a [DesignConstructionOperandGroup],
    pub(crate) faces: &'a [DesignFaceSourceGroup],
    pub(crate) profiles: &'a HashMap<(String, u32), PlanarProfileRef>,
    pub(crate) loft_sections: &'a HashMap<(String, u32, u32), ProfileRef>,
    pub(crate) placements: &'a [DesignSketchPlacement],
    pub(crate) curves: &'a [SketchCurveIdentity],
    pub(crate) sketches: &'a [Sketch],
    pub(crate) spatial_sketches: &'a [SpatialSketch],
    pub(crate) entities: &'a [SketchEntity],
    pub(crate) trimmed: &'a TrimmedRegions,
    pub(crate) linear_tolerance: f64,
    pub(crate) work: &'a ProfileGeometryWork,
}

struct PureOperandSources<'a> {
    profiles: &'a HashMap<(String, u32), PlanarProfileRef>,
    placements: &'a [DesignSketchPlacement],
    curves: &'a [SketchCurveIdentity],
    spatial_sketches: &'a [SpatialSketch],
    entities: &'a [SketchEntity],
    trimmed: &'a TrimmedRegions,
    linear_tolerance: f64,
}

impl PureOperandSources<'_> {
    fn pure_loft_section_profile(
        &self,
        profile: &ProfileRef,
        sketches: &FastMap<&SketchId, &Sketch>,
    ) -> Option<DesignSelectedProfile> {
        let held = |id: &SketchId| sketches.get(id).copied();
        match profile {
            ProfileRef::Planar(PlanarProfileRef::Sketch(sketch)) => {
                Some(DesignSelectedProfile::Sketch(sketch.clone()))
            }
            ProfileRef::Planar(PlanarProfileRef::SketchRegions {
                sketch,
                regions: selected,
            }) => Some(DesignSelectedProfile::Regions(DesignSelectedRegions {
                sketch: sketch.clone(),
                regions: regions(held(sketch)?, self.entities, self.trimmed, selected)?,
            })),
            ProfileRef::Planar(PlanarProfileRef::SketchProfiles { .. }) => None,
            ProfileRef::Planar(PlanarProfileRef::SketchEntities { entities, .. }) => Some(
                DesignSelectedProfile::Entities(entities.iter().cloned().collect()),
            ),
            ProfileRef::Planar(PlanarProfileRef::SketchSelection { sketch, .. }) => {
                Some(DesignSelectedProfile::WithinSketch(sketch.clone()))
            }
            ProfileRef::SpatialSketchProfiles { sketch, profiles } => {
                if profiles.len() > 1 {
                    return Some(DesignSelectedProfile::WithinSpatialSketch(sketch.clone()));
                }
                spatial_profile_curves(profile, self.spatial_sketches)
            }
            ProfileRef::SpatialSketchEntities { entities, .. } => Some(
                DesignSelectedProfile::SpatialEntities(entities.iter().cloned().collect()),
            ),
            ProfileRef::SpatialSketchPieces { pieces, .. } => Some(
                DesignSelectedProfile::SpatialPieces(pieces.as_slice().to_vec()),
            ),
            ProfileRef::SpatialSketchSelection { sketch, .. } => {
                Some(DesignSelectedProfile::WithinSpatialSketch(sketch.clone()))
            }
            ProfileRef::Planar(_) => None,
        }
    }

    fn bound_regions(
        &self,
        stream: &str,
        operand: &DesignSketchProfileOperand,
        sketches: &FastMap<&SketchId, &Sketch>,
    ) -> Option<DesignProfileRegions> {
        let key = (stream.to_owned(), operand.record_index);
        let PlanarProfileRef::SketchRegions { sketch, regions } = self.profiles.get(&key)? else {
            return None;
        };
        let held = sketches.get(sketch).copied()?;
        Some(DesignProfileRegions {
            record_index: operand.record_index,
            selected: DesignSelectedRegions {
                regions: self::regions(held, self.entities, self.trimmed, regions.iter())?,
                sketch: sketch.clone(),
            },
        })
    }

    fn regions(
        &self,
        stream: &str,
        operand: &DesignSketchProfileOperand,
        sketches: &FastMap<&SketchId, &Sketch>,
    ) -> Option<DesignProfileRegions> {
        let id = crate::record_ids::neutral_sketch_id(DesignSketchPlacement::sole_of_suffix(
            self.placements,
            stream,
            operand.entity_id.suffix(),
        )?);
        let sketch = sketches.get(&id).copied()?;
        let loops = stated_regions(
            stream,
            operand,
            sketch,
            self.curves,
            self.entities,
            self.linear_tolerance,
        )?;
        Some(DesignProfileRegions {
            record_index: operand.record_index,
            selected: DesignSelectedRegions {
                regions: regions(sketch, self.entities, self.trimmed, &loops)?,
                sketch: id,
            },
        })
    }
}

impl OperandSources<'_> {
    fn pure(&self) -> PureOperandSources<'_> {
        PureOperandSources {
            profiles: self.profiles,
            placements: self.placements,
            curves: self.curves,
            spatial_sketches: self.spatial_sketches,
            entities: self.entities,
            trimmed: self.trimmed,
            linear_tolerance: self.linear_tolerance,
        }
    }

    fn sketch_profiles_loft_section(
        &self,
        sketch: &SketchId,
        profiles: &[u32],
        sketches: &FastMap<&SketchId, &Sketch>,
    ) -> Option<DesignSelectedProfile> {
        let held = sketches.get(sketch).copied()?;
        let regions = nested_regions(
            held,
            self.entities,
            profiles,
            self.linear_tolerance,
            self.work,
        )?;
        let leaves = regions.iter().all(|region| region.holes.is_empty());
        (leaves || loops_hold_every_curve(held, self.entities)).then_some(())?;
        Some(DesignSelectedProfile::Regions(DesignSelectedRegions {
            sketch: sketch.clone(),
            regions,
        }))
    }
}

/// The boundary curves that `profile` selects in a spatial Sketch, profile by
/// profile, or the stated pieces around its regions.
fn spatial_profile_curves(
    profile: &ProfileRef,
    spatial_sketches: &[SpatialSketch],
) -> Option<DesignSelectedProfile> {
    let (sketch, profiles) = match profile {
        ProfileRef::SpatialSketchProfiles { sketch, profiles } => (sketch, profiles),
        ProfileRef::SpatialSketchPieces { pieces, .. } => {
            return Some(DesignSelectedProfile::SpatialPieces(
                pieces.as_slice().to_vec(),
            ));
        }
        _ => return None,
    };
    let held = spatial_sketches
        .iter()
        .find(|candidate| candidate.id == *sketch)?;
    let mut entities = Vec::new();
    for index in profiles.as_slice() {
        let profile = held.profiles.get(usize::try_from(*index).ok()?)?;
        entities.extend(profile.boundary.iter().map(|usage| usage.entity.clone()));
    }
    (!entities.is_empty()).then_some(DesignSelectedProfile::SpatialEntities(entities))
}

/// Returns the losses of each Extrude whose operands name several sketches.
pub(crate) fn bind_operand_regions(
    scopes: &mut [DesignParameterScope],
    sources: &OperandSources<'_>,
) -> Vec<LossNote> {
    enum LoftJob<'a> {
        Pure(usize),
        WithWork(&'a SketchId, &'a [u32]),
    }
    struct ScopeStage<'a> {
        operands: Vec<(u32, usize)>,
        has_separate: bool,
        lofts: Vec<(u32, LoftJob<'a>)>,
    }
    let mut sketches = FastMap::default();
    for sketch in sources.sketches {
        sketches.entry(&sketch.id).or_insert(sketch);
    }
    let mut grouped = HashMap::<_, Vec<_>>::new();
    let mut groups_by_scope =
        FastMap::<(Option<&str>, u32), Vec<&DesignConstructionOperandGroup>>::default();
    for group in sources.groups {
        let key = (native_stream(&group.id), group.scope_record_index);
        groups_by_scope.entry(key).or_default().push(group);
        if let Some(operand) = &group.sketch_profile {
            grouped.entry(key).or_default().push(operand);
        }
    }
    for face in sources.faces {
        for operand in face.source_profiles.iter().flatten() {
            grouped
                .entry((native_stream(&face.id), face.scope_record_index))
                .or_default()
                .push(operand);
        }
    }
    let mut operand_jobs = Vec::<(&str, &DesignSketchProfileOperand)>::new();
    let mut pure_loft_jobs = Vec::<&ProfileRef>::new();
    let mut stages = Vec::with_capacity(scopes.len());
    for scope in scopes.iter() {
        let stream = native_stream(&scope.id);
        let grouped = grouped.get(&(stream, scope.record_index));
        let separate = scope
            .extrude_native_profiles()
            .filter(|profiles| separate_sketch_profiles(profiles))
            .unwrap_or_default();
        let mut operands = Vec::new();
        if let Some(stream) = stream {
            for operand in scope
                .sketch_profiles()
                .chain(separate)
                .chain(grouped.into_iter().flatten().copied())
            {
                let job_idx = operand_jobs.len();
                operand_jobs.push((stream, operand));
                operands.push((operand.record_index, job_idx));
            }
        }
        let mut lofts = Vec::new();
        if let Some(stream) = stream {
            if let Some(scope_groups) = groups_by_scope.get(&(Some(stream), scope.record_index)) {
                for group in scope_groups {
                    let key = (
                        stream.to_owned(),
                        group.scope_record_index,
                        group.record_index,
                    );
                    let Some(profile_ref) = sources.loft_sections.get(&key) else {
                        continue;
                    };
                    let job = match profile_ref {
                        ProfileRef::Planar(PlanarProfileRef::SketchProfiles {
                            sketch,
                            profiles,
                        }) => LoftJob::WithWork(sketch, profiles),
                        _ => {
                            let job_idx = pure_loft_jobs.len();
                            pure_loft_jobs.push(profile_ref);
                            LoftJob::Pure(job_idx)
                        }
                    };
                    lofts.push((group.record_index, job));
                }
            }
        }
        stages.push(ScopeStage {
            operands,
            has_separate: !separate.is_empty(),
            lofts,
        });
    }

    let pure = sources.pure();
    let workers = cadmpeg_core::parallelism();
    let mut operand_results: Vec<Option<DesignProfileRegions>> = Schedule::at_once(workers)
        .when(operand_jobs.len() >= 4)
        .map(operand_jobs.len(), |idx| {
            let (stream, operand) = operand_jobs[idx];
            pure.bound_regions(stream, operand, &sketches)
                .or_else(|| pure.regions(stream, operand, &sketches))
        });
    drop(operand_jobs);
    let mut pure_loft_results: Vec<Option<DesignSelectedProfile>> = Schedule::at_once(workers)
        .when(pure_loft_jobs.len() >= 4)
        .map(pure_loft_jobs.len(), |idx| {
            pure.pure_loft_section_profile(pure_loft_jobs[idx], &sketches)
        });

    let mut losses = Vec::new();
    for (scope, stage) in scopes.iter_mut().zip(stages) {
        let mut bound = Vec::<DesignProfileRegions>::new();
        for (record_index, job_idx) in stage.operands {
            if bound.iter().any(|held| held.record_index == record_index) {
                continue;
            }
            if let Some(region) = operand_results[job_idx].take() {
                bound.push(region);
            }
        }
        if stage.has_separate {
            if let Some(separate) = scope
                .extrude_native_profiles()
                .filter(|profiles| separate_sketch_profiles(profiles))
            {
                let key = (native_stream(&scope.id), scope.record_index);
                let held = groups_by_scope.get(&key).map_or(&[][..], Vec::as_slice);
                let others = other_profile_members(separate, held);
                losses.extend(separate_profile_losses(
                    &crate::record_ids::neutral_feature_id(scope),
                    separate,
                    &bound,
                    others,
                ));
            }
        }
        scope.profile_regions = bound;
        let mut group_profiles = Vec::<DesignGroupProfile>::new();
        for (group_record_index, job) in stage.lofts {
            let selected = match job {
                LoftJob::Pure(job_idx) => pure_loft_results[job_idx].take(),
                LoftJob::WithWork(sketch, profiles) => {
                    sources.sketch_profiles_loft_section(sketch, profiles, &sketches)
                }
            };
            if let Some(selected) = selected {
                group_profiles.push(DesignGroupProfile {
                    group_record_index,
                    selected,
                });
            }
        }
        scope.group_profiles = group_profiles;
    }
    losses
}

/// The number of members of the profile groups of `scope` that are neither one
/// of `operands` nor a group.
fn other_profile_members(
    operands: &[DesignSketchProfileOperand],
    held: &[&DesignConstructionOperandGroup],
) -> usize {
    held.iter()
        .filter(|group| group.role() == DesignOperandRole::PROFILE)
        .flat_map(|group| group.members())
        .filter(|member| {
            !operands
                .iter()
                .any(|operand| operand.record_index == member.value)
                && !held.iter().any(|group| group.record_index == member.value)
        })
        .count()
}

/// The losses of the Extrude `feature`, whose `operands` name several
/// sketches. `bound` holds the regions that are read, and `others` counts the
/// further members of the profile.
fn separate_profile_losses(
    feature: &FeatureId,
    operands: &[DesignSketchProfileOperand],
    bound: &[DesignProfileRegions],
    others: usize,
) -> Vec<LossNote> {
    let listed = operands.len();
    let is_read = |operand: &&DesignSketchProfileOperand| {
        bound
            .iter()
            .any(|held| held.record_index == operand.record_index)
    };
    let read = operands.iter().filter(is_read).count();
    let mut losses = operands
        .iter()
        .filter(is_read)
        .filter_map(profile_flags_assumption_loss)
        .collect::<Vec<_>>();
    if read > 1 {
        losses.push(F3dLossCode::FeatureExtrudeProfileGroupUnionAssumed.note(format!(
            "Feature {feature} is read to extrude the regions of {read} of its {listed} Sketch-profile operands together; the operands name several Sketches (DR-165)."
        )).with_entity(feature.as_str()));
    }
    if let Some(unread) = listed.checked_sub(read).filter(|&unread| unread > 0) {
        losses.push(F3dLossCode::FeatureExtrudeProfileGroupNative.note(format!(
            "Feature {feature} keeps {unread} of its {listed} Sketch-profile operands as native picks, because their regions are not read (DR-165)."
        )).with_entity(feature.as_str()));
    }
    if others > 0 {
        losses.push(F3dLossCode::FeatureExtrudeProfileGroupNative.note(format!(
            "The profile of Feature {feature} states {others} further member(s) beside its {listed} Sketch-profile operands, each as a pick of its own; how the Extrude combines them with the Sketch regions is not resolved (DR-165)."
        )).with_entity(feature.as_str()));
    }
    losses
}

/// The faces of an inferred face profile, whose rule gives one face to each
/// member in member order. The slots stay as `own` states them where `slots`
/// are no such assignment.
fn assigned_slots(own: Vec<Option<i64>>, slots: &[i64]) -> Vec<Option<i64>> {
    let agrees = own.len() == slots.len()
        && own
            .iter()
            .zip(slots)
            .all(|(own, slot)| own.is_none_or(|own| own == *slot));
    if agrees {
        slots.iter().copied().map(Some).collect()
    } else {
        own
    }
}

fn member_slots(
    group: &DesignConstructionOperandGroup,
    operands: &Operands<'_, DesignFaceOperand>,
) -> Vec<Option<i64>> {
    group
        .members()
        .iter()
        .map(|member| {
            let operand = operands.at(group, member.value).next()?;
            match operand.resolved_face_slots[..] {
                [slot] => Some(slot),
                _ => None,
            }
        })
        .collect()
}

fn profile_staged<'a>(
    profile: &'a PlanarProfileRef,
    sources: &Sources<'_>,
    sketches: &FastMap<&SketchId, &'a Sketch>,
    pending: &mut Vec<PendingRegion<'a>>,
) -> Option<StagedProfile> {
    let held = |id: &SketchId| sketches.get(id).copied();
    match profile {
        PlanarProfileRef::Sketch(sketch) => Some(StagedProfile::Ready(
            DesignSelectedProfile::Sketch(sketch.clone()),
        )),
        PlanarProfileRef::SketchRegions {
            sketch,
            regions: selected,
        } => {
            let held = held(sketch)?;
            pending.extend(selected.iter().map(|region| (held, region)));
            Some(StagedProfile::Regions {
                sketch: sketch.clone(),
                count: selected.len(),
            })
        }
        PlanarProfileRef::SketchProfiles { sketch, profiles } => {
            let held = held(sketch)?;
            loops_hold_every_curve(held, sources.entities).then_some(())?;
            let regions = nested_regions(
                held,
                sources.entities,
                profiles,
                sources.linear_tolerance,
                sources.work,
            )?;
            let mut seen = HashSet::new();
            let all_leaf_unique = profiles.iter().all(|index| {
                usize::try_from(*index)
                    .ok()
                    .is_some_and(|idx| seen.insert(idx))
            }) && regions.iter().all(|region| region.holes.is_empty());
            if !all_leaf_unique {
                return None;
            }
            Some(StagedProfile::Ready(DesignSelectedProfile::Regions(
                DesignSelectedRegions {
                    sketch: sketch.clone(),
                    regions,
                },
            )))
        }
        PlanarProfileRef::SketchEntities { entities, .. } => Some(StagedProfile::Ready(
            DesignSelectedProfile::Entities(entities.iter().cloned().collect()),
        )),
        _ => None,
    }
}

fn regions<'a>(
    sketch: &Sketch,
    entities: &[SketchEntity],
    trimmed: &TrimmedRegions,
    selected: impl IntoIterator<Item = &'a SketchProfileRegion>,
) -> Option<Vec<SketchRegion>> {
    selected
        .into_iter()
        .map(|selected| region(sketch, entities, trimmed, selected))
        .collect()
}

fn region(
    sketch: &Sketch,
    entities: &[SketchEntity],
    trimmed: &TrimmedRegions,
    selected: &SketchProfileRegion,
) -> Option<SketchRegion> {
    match selected {
        SketchProfileRegion::Loops { loops } => loop_region(sketch, loops),
        SketchProfileRegion::Trimmed {
            outer_boundary,
            hole_boundaries,
        } => trimmed.region(entities, &sketch.id, outer_boundary, hole_boundaries),
    }
}

fn loop_region(sketch: &Sketch, loops: &SketchProfileLoops) -> Option<SketchRegion> {
    let ring = |index: u32| ring(sketch, usize::try_from(index).ok()?);
    Some(SketchRegion {
        outer: ring(loops.outer())?,
        holes: loops
            .holes()
            .iter()
            .map(|index| ring(*index))
            .collect::<Option<_>>()?,
        ..SketchRegion::new()
    })
}

fn ring(sketch: &Sketch, index: usize) -> Option<Vec<BoundaryUse>> {
    let ring = sketch.profiles.get(index)?;
    let uses = ring
        .iter()
        .map(|usage| BoundaryUse::whole(usage.entity.clone()));
    Some(uses.collect())
}

fn loops_hold_every_curve(sketch: &Sketch, entities: &[SketchEntity]) -> bool {
    entities.iter().all(|entity: &SketchEntity| {
        entity.sketch != sketch.id
            || entity.construction
            || matches!(
                entity.geometry,
                SketchGeometry::Curve(PlanarCurve::Point(_))
            )
            || sketch
                .profiles
                .iter()
                .flatten()
                .any(|usage| usage.entity == *entity.id())
    })
}

fn nested_regions(
    sketch: &Sketch,
    entities: &[SketchEntity],
    selected: &[u32],
    tolerance: f64,
    work: &ProfileGeometryWork,
) -> Option<Vec<SketchRegion>> {
    let nesting = profile_nesting(sketch, entities, tolerance, work);
    work.finish_selection();
    let nesting = nesting?;
    selected
        .iter()
        .map(|index| {
            let index = usize::try_from(*index).ok()?;
            Some(SketchRegion {
                outer: ring(sketch, index)?,
                holes: nesting
                    .inside(index)
                    .iter()
                    .map(|hole| ring(sketch, *hole))
                    .collect::<Option<_>>()?,
                ..SketchRegion::new()
            })
        })
        .collect()
}

#[cfg(test)]
mod tests;
