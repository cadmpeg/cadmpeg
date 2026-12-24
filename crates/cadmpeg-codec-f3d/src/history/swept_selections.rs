// SPDX-License-Identifier: Apache-2.0
//! What extrusions and revolutions select as their profiles, axes and limits.

use crate::design::sketches::{Sketch, SketchEntity, SketchGeometry, SpatialSketch};
use crate::history_records::fast_map::FastMap;
use cadmpeg_ir::design::ops::sketch::PlanarCurve;
use std::collections::{HashMap, HashSet};

use crate::design::profiles::{
    NonEmpty, PlanarProfileRef, ProfileRef, SketchProfileBoundaryUse, SketchProfileLoops,
    SketchProfileRegion,
};
use cadmpeg_ir::design::ids::SketchId;
use cadmpeg_ir::design::selection::{BoundaryUse, SketchRegion};
use cadmpeg_ir::report::loss::LossNote;

use crate::design::decode::operands::sketch_profiles::separate_sketch_profiles;
use crate::design::extrude_travel::LimitGroups;
use crate::design::extrusions::Extrusion;
use crate::design::face_resolve::{body_recipe_faces, group_faces};
use crate::design::profile_select::ellipse_rings::stated_regions;
use crate::design::revolutions::Revolution;
use crate::design::trimmed_regions::TrimmedRegions;
use crate::history::extrude_target::Targets;
use crate::ids::native_stream;
use crate::loss::F3dLossCode;
use crate::records::feature::path_features::DesignRevolveTravel;
use crate::records::feature::scope::{DesignParameterScope, DesignScopePayload};
use crate::records::feature::swept_selection::{
    DesignGroupProfile, DesignProfileRegions, DesignSelectedProfile, DesignSelectedRegions,
    DesignSweptSelection,
};
use crate::records::sketch_geometry::SketchCurveIdentity;
use crate::records::sketch_placement::DesignSketchPlacement;
use crate::records::topology::body_recipe::DesignBodyRecipeOperand;
use crate::records::topology::construction::{
    DesignConstructionOperandGroup, DesignGroupEntity, DesignGroupSelection,
};
use crate::records::topology::extrude_selection::{DesignExtrudeFaceRole, DesignOperandRole};
use crate::records::topology::face::{DesignFaceOperand, DesignFaceSourceGroup};
use crate::records::topology::sketch_profile::DesignSketchProfileOperand;

/// The records that show what a scope selects.
pub(crate) struct Sources<'a> {
    pub(crate) scopes: &'a [DesignParameterScope],
    pub(crate) groups: &'a [DesignConstructionOperandGroup],
    pub(crate) faces: &'a [DesignFaceOperand],
    pub(crate) bodies: &'a [DesignBodyRecipeOperand],
    pub(crate) sketches: &'a [Sketch],
    pub(crate) entities: &'a [SketchEntity],
    pub(crate) trimmed: &'a TrimmedRegions,
    pub(crate) linear_tolerance: f64,
}

/// The profile and the axis of each scope, and the faces of each group, that
/// an extrusion or a revolution selects.
#[derive(Default)]
pub(crate) struct Selected {
    scopes: HashMap<String, DesignSweptSelection>,
    groups: HashMap<String, DesignGroupSelection>,
}

#[derive(Clone, Copy)]
struct PendingTrimmed<'a> {
    sketch: &'a SketchId,
    outer: &'a [SketchProfileBoundaryUse],
    holes: &'a [NonEmpty<SketchProfileBoundaryUse>],
}

enum StagedRegion {
    Ready(SketchRegion),
    Pending(usize),
}

enum StagedProfile {
    Ready(DesignSelectedProfile),
    PendingRegions {
        sketch: SketchId,
        regions: Vec<StagedRegion>,
    },
}

/// What the extrusions, with the faces that some of them end at, and the
/// revolutions select.
pub(crate) fn read(
    (extrusions, targets): (&[Extrusion<'_>], &Targets),
    revolutions: &[Revolution<'_>],
    sources: &Sources<'_>,
) -> Selected {
    let mut selected = Selected::default();
    let mut sketches = FastMap::default();
    for sketch in sources.sketches {
        sketches.entry(&sketch.id).or_insert(sketch);
    }
    let mut pending = Vec::<PendingTrimmed<'_>>::new();
    let total = extrusions.len() + revolutions.len();
    let mut staged = Vec::with_capacity(total);
    for extrusion in extrusions {
        let planar = extrusion.profile.planar();
        let prof =
            planar.and_then(|planar| profile_staged(planar, sources, &sketches, &mut pending));
        let face_pick = match planar {
            Some(PlanarProfileRef::HistoricalFaces {
                state_id,
                slots,
                native,
            }) if native.len() == 1 => Some((
                native[0].as_str(),
                *state_id,
                slots.as_slice(),
                extrusion.inferred,
            )),
            _ => None,
        };
        staged.push((extrusion.scope, prof, None, extrusion.inferred, face_pick));
    }
    for revolution in revolutions {
        let planar = revolution.profile.as_ref();
        let prof =
            planar.and_then(|planar| profile_staged(planar, sources, &sketches, &mut pending));
        let face_pick = match planar {
            Some(PlanarProfileRef::HistoricalFaces {
                state_id,
                slots,
                native,
            }) if native.len() == 1 => Some((
                native[0].as_str(),
                *state_id,
                slots.as_slice(),
                revolution.inferred,
            )),
            _ => None,
        };
        staged.push((
            revolution.scope,
            prof,
            revolution.axis.clone(),
            revolution.inferred,
            face_pick,
        ));
    }
    let resolve_pending = |index: usize| {
        let PendingTrimmed {
            sketch,
            outer,
            holes,
        } = pending[index];
        sources
            .trimmed
            .region(sources.entities, sketch, outer, holes)
    };
    let resolved_pending: Vec<Option<SketchRegion>> = if pending.len() >= 16 {
        crate::scoped::ordered(pending.len(), resolve_pending)
    } else {
        (0..pending.len()).map(resolve_pending).collect()
    };
    for (scope, prof, axis, inferred, face_pick) in staged {
        let prof = prof.and_then(|staged| match staged {
            StagedProfile::Ready(prof) => Some(prof),
            StagedProfile::PendingRegions { sketch, regions } => {
                let regions = regions
                    .into_iter()
                    .map(|region| match region {
                        StagedRegion::Ready(r) => Some(r),
                        StagedRegion::Pending(idx) => resolved_pending[idx].clone(),
                    })
                    .collect::<Option<Vec<_>>>()?;
                Some(DesignSelectedProfile::Regions(DesignSelectedRegions {
                    sketch,
                    regions,
                }))
            }
        });
        let selection = DesignSweptSelection {
            profile: prof,
            axis,
            inferred,
        };
        selected.scope(scope, selection);
        if let Some((group, state_id, slots, inferred)) = face_pick {
            selected.faces(sources, group, state_id, slots, inferred);
        }
    }
    let mut groups = HashMap::<_, Vec<_>>::new();
    for group in sources.groups {
        let key = (native_stream(&group.id), group.scope_record_index);
        groups.entry(key).or_default().push(group);
    }
    for scope in sources.scopes {
        let key = (native_stream(&scope.id), scope.record_index);
        let groups = groups.get(&key).map_or(&[][..], Vec::as_slice);
        for (group, state_id, slots) in limits(scope, groups, targets, sources) {
            selected.faces(sources, &group, state_id, &slots, false);
        }
    }
    selected
}

impl Selected {
    fn scope(&mut self, scope: &DesignParameterScope, selection: DesignSweptSelection) {
        if selection.profile.is_some() || selection.axis.is_some() {
            self.scopes.insert(scope.id.clone(), selection);
        }
    }

    /// State the faces `slots`, which the group `native` selects in a state.
    fn faces(
        &mut self,
        sources: &Sources<'_>,
        native: &str,
        state_id: i64,
        slots: &[i64],
        inferred: bool,
    ) {
        if let Some(group) = sources.groups.iter().find(|group| group.id == native) {
            let selection = DesignGroupSelection {
                entity: DesignGroupEntity::Face,
                state_id,
                member_slots: member_slots(group, sources.faces),
                slots: slots.to_vec(),
                inferred,
                member_evidence: Vec::new(),
            };
            self.groups.insert(native.to_owned(), selection);
        }
    }

    /// State the selections on the records.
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

/// The groups of `groups`, the groups of `scope`, that limit it, and the state
/// and the faces that each selects.
fn limits(
    scope: &DesignParameterScope,
    groups: &[&DesignConstructionOperandGroup],
    targets: &Targets,
    sources: &Sources<'_>,
) -> Vec<(String, i64, Vec<i64>)> {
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
                let LimitGroups { start, ends } = LimitGroups::read(prologue, groups);
                start.into_iter().chain(ends).collect()
            }
            None => Vec::new(),
        },
    };
    let target = targets.get(scope.id.as_str());
    let limit = |group: &DesignConstructionOperandGroup| {
        let (state_id, slots) = match target {
            _ if group.extrude_face_role().is_none() => {
                body_recipe_faces(scope, group, sources.bodies)
            }
            Some(target)
                if group.extrude_face_role() == Some(DesignExtrudeFaceRole::Termination) =>
            {
                target.face.map(|(state_id, slot)| (state_id, vec![slot]))
            }
            _ => group_faces(scope, group, sources.faces),
        }?;
        Some((group.id.clone(), state_id, slots))
    };
    ends.into_iter().filter_map(limit).collect()
}

/// The sketches that operands name regions of.
pub(crate) struct OperandSources<'a> {
    pub(crate) groups: &'a [DesignConstructionOperandGroup],
    /// The Face source carriers, whose source pairs hold sketch-profile operands.
    pub(crate) faces: &'a [DesignFaceSourceGroup],
    /// The profile that the profile binder resolved for each Loft section and
    /// Face source operand, by stream and operand record index.
    pub(crate) profiles: &'a HashMap<(String, u32), PlanarProfileRef>,
    /// The profile resolved for each Loft section group, by stream, scope
    /// record index, and group record index.
    pub(crate) loft_sections: &'a HashMap<(String, u32, u32), ProfileRef>,
    pub(crate) placements: &'a [DesignSketchPlacement],
    pub(crate) curves: &'a [SketchCurveIdentity],
    pub(crate) sketches: &'a [Sketch],
    pub(crate) spatial_sketches: &'a [SpatialSketch],
    pub(crate) entities: &'a [SketchEntity],
    pub(crate) trimmed: &'a TrimmedRegions,
    pub(crate) linear_tolerance: f64,
}

impl OperandSources<'_> {
    fn loft_section_profile(&self, profile: &ProfileRef) -> Option<DesignSelectedProfile> {
        let held = |id: &SketchId| self.sketches.iter().find(|sketch| sketch.id == *id);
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
            ProfileRef::Planar(PlanarProfileRef::SketchProfiles { sketch, profiles }) => {
                let held = held(sketch)?;
                let regions = nested_regions(held, self.entities, profiles, self.linear_tolerance)
                    .or_else(|| {
                        let nesting = crate::design::geometry::profile_nesting(
                            held,
                            self.entities,
                            self.linear_tolerance,
                        )?;
                        profiles
                            .iter()
                            .map(|index| {
                                let idx = usize::try_from(*index).ok()?;
                                let outer = ring(held, idx)?;
                                nesting.inside(idx).is_empty().then_some(())?;
                                Some(SketchRegion {
                                    outer,
                                    holes: Vec::new(),
                                })
                            })
                            .collect()
                    })?;
                Some(DesignSelectedProfile::Regions(DesignSelectedRegions {
                    sketch: sketch.clone(),
                    regions,
                }))
            }
            ProfileRef::Planar(PlanarProfileRef::SketchEntities { entities, .. }) => Some(
                DesignSelectedProfile::Entities(entities.iter().cloned().collect()),
            ),
            ProfileRef::Planar(PlanarProfileRef::SketchSelection { sketch, .. }) => {
                Some(DesignSelectedProfile::WithinSketch(sketch.clone()))
            }
            ProfileRef::SpatialSketchProfiles { sketch, profiles } => {
                let [index] = profiles.as_slice() else {
                    return Some(DesignSelectedProfile::WithinSpatialSketch(sketch.clone()));
                };
                let held = self
                    .spatial_sketches
                    .iter()
                    .find(|candidate| candidate.id == *sketch)?;
                let profile = held.profiles.get(usize::try_from(*index).ok()?)?;
                let entities = profile
                    .boundary
                    .iter()
                    .map(|usage| usage.entity.clone())
                    .collect::<Vec<_>>();
                (!entities.is_empty()).then_some(DesignSelectedProfile::SpatialEntities(entities))
            }
            ProfileRef::SpatialSketchEntities { entities, .. } => Some(
                DesignSelectedProfile::SpatialEntities(entities.iter().cloned().collect()),
            ),
            ProfileRef::SpatialSketchSelection { sketch, .. } => {
                Some(DesignSelectedProfile::WithinSpatialSketch(sketch.clone()))
            }
            ProfileRef::Planar(_) => None,
        }
    }
    /// The regions of the profile that the profile binder resolved for
    /// `operand` of `stream`.
    fn bound_regions(
        &self,
        stream: &str,
        operand: &DesignSketchProfileOperand,
    ) -> Option<DesignProfileRegions> {
        let key = (stream.to_owned(), operand.record_index);
        let PlanarProfileRef::SketchRegions { sketch, regions } = self.profiles.get(&key)? else {
            return None;
        };
        let held = self.sketches.iter().find(|held| held.id == *sketch)?;
        Some(DesignProfileRegions {
            record_index: operand.record_index,
            selected: DesignSelectedRegions {
                regions: self::regions(held, self.entities, self.trimmed, regions.iter())?,
                sketch: sketch.clone(),
            },
        })
    }

    /// The regions that `operand` of `stream` stores, where the sketch holds
    /// the curves of every one.
    fn regions(
        &self,
        stream: &str,
        operand: &DesignSketchProfileOperand,
    ) -> Option<DesignProfileRegions> {
        let mut placements = self.placements.iter().filter(|placement| {
            native_stream(&placement.id) == Some(stream)
                && placement.entity_id.suffix() == operand.entity_id.suffix()
        });
        let id = crate::record_ids::neutral_sketch_id(placements.next()?);
        if placements.next().is_some() {
            return None;
        }
        let sketch = self.sketches.iter().find(|sketch| sketch.id == id)?;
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

/// State the regions that the sketch profile operands of each scope select.
/// Returns the losses of each Extrude whose operands name several sketches.
pub(crate) fn bind_operand_regions(
    scopes: &mut [DesignParameterScope],
    sources: &OperandSources<'_>,
) -> Vec<LossNote> {
    let mut losses = Vec::new();
    let mut grouped = HashMap::<_, Vec<_>>::new();
    for group in sources.groups {
        if let Some(operand) = &group.sketch_profile {
            grouped
                .entry((native_stream(&group.id), group.scope_record_index))
                .or_default()
                .push(operand);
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
    for scope in scopes {
        let stream = native_stream(&scope.id);
        let grouped = grouped.get(&(stream, scope.record_index));
        let separate = scope
            .extrude_native_profiles()
            .filter(|profiles| separate_sketch_profiles(profiles))
            .unwrap_or_default();
        let operands = scope
            .sketch_profiles()
            .chain(separate)
            .chain(grouped.into_iter().flatten().copied());
        let mut bound = Vec::<DesignProfileRegions>::new();
        for operand in operands {
            if bound
                .iter()
                .any(|held| held.record_index == operand.record_index)
            {
                continue;
            }
            bound.extend(stream.and_then(|stream| {
                sources
                    .bound_regions(stream, operand)
                    .or_else(|| sources.regions(stream, operand))
            }));
        }
        if !separate.is_empty() {
            let others = other_profile_members(scope, separate, sources.groups);
            losses.extend(separate_profile_losses(
                scope.record_index,
                separate,
                &bound,
                others,
            ));
        }
        scope.profile_regions = bound;
        let mut group_profiles = Vec::<DesignGroupProfile>::new();
        if let Some(stream) = stream {
            for group in sources
                .groups
                .iter()
                .filter(|group| group.scope_record_index == scope.record_index)
            {
                if native_stream(&group.id) != Some(stream) {
                    continue;
                }
                let key = (
                    stream.to_owned(),
                    group.scope_record_index,
                    group.record_index,
                );
                let Some(profile_ref) = sources.loft_sections.get(&key) else {
                    continue;
                };
                let Some(selected) = sources.loft_section_profile(profile_ref) else {
                    continue;
                };
                group_profiles.push(DesignGroupProfile {
                    group_record_index: group.record_index,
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
    scope: &DesignParameterScope,
    operands: &[DesignSketchProfileOperand],
    groups: &[DesignConstructionOperandGroup],
) -> usize {
    let stream = native_stream(&scope.id);
    let held = groups
        .iter()
        .filter(|group| {
            group.scope_record_index == scope.record_index && native_stream(&group.id) == stream
        })
        .collect::<Vec<_>>();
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

/// The losses of the Extrude scope at `scope`, whose `operands` name several
/// sketches. `bound` holds the regions that are read, and `others` counts the
/// further members of the profile.
fn separate_profile_losses(
    scope: u32,
    operands: &[DesignSketchProfileOperand],
    bound: &[DesignProfileRegions],
    others: usize,
) -> Vec<LossNote> {
    let listed = operands.len();
    let read = operands
        .iter()
        .filter(|operand| {
            bound
                .iter()
                .any(|held| held.record_index == operand.record_index)
        })
        .count();
    let mut losses = Vec::new();
    if read > 1 {
        losses.push(F3dLossCode::FeatureExtrudeProfileGroupUnionAssumed.note(format!(
            "Extrude scope record {scope} is read to extrude the regions of {read} of its {listed} Sketch-profile operands together; the operands name several Sketches (DR-165)."
        )));
    }
    if read < listed {
        losses.push(F3dLossCode::FeatureExtrudeProfileGroupNative.note(format!(
            "Extrude scope record {scope} keeps {} of its {listed} Sketch-profile operands as native picks, because their regions are not read (DR-165).",
            listed - read
        )));
    }
    if others > 0 {
        losses.push(F3dLossCode::FeatureExtrudeProfileGroupNative.note(format!(
            "The profile of Extrude scope record {scope} states {others} further member(s) beside its {listed} Sketch-profile operands, each as a pick of its own; how the Extrude combines them with the Sketch regions is not resolved (DR-165)."
        )));
    }
    losses
}

fn member_slots(
    group: &DesignConstructionOperandGroup,
    operands: &[DesignFaceOperand],
) -> Vec<Option<i64>> {
    group
        .members()
        .iter()
        .map(|member| {
            let operand = operands.iter().find(|operand| {
                operand.scope_record_index == group.scope_record_index
                    && operand.record_index() == member.value
                    && native_stream(&operand.id) == native_stream(&group.id)
            })?;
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
    sketches: &FastMap<&SketchId, &Sketch>,
    pending: &mut Vec<PendingTrimmed<'a>>,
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
            let mut staged_regions = Vec::with_capacity(selected.len());
            for region in selected {
                match region {
                    SketchProfileRegion::Loops { loops } => {
                        staged_regions.push(StagedRegion::Ready(loop_region(held, loops)?));
                    }
                    SketchProfileRegion::Trimmed {
                        outer_boundary,
                        hole_boundaries,
                    } => {
                        staged_regions.push(StagedRegion::Pending(pending.len()));
                        pending.push(PendingTrimmed {
                            sketch,
                            outer: outer_boundary,
                            holes: hole_boundaries,
                        });
                    }
                }
            }
            Some(StagedProfile::PendingRegions {
                sketch: sketch.clone(),
                regions: staged_regions,
            })
        }
        PlanarProfileRef::SketchProfiles { sketch, profiles } => {
            let held = held(sketch)?;
            let regions =
                nested_regions(held, sources.entities, profiles, sources.linear_tolerance)?;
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

/// The regions of `sketch` that `selected` bounds.
fn regions<'a>(
    sketch: &Sketch,
    entities: &[SketchEntity],
    trimmed: &TrimmedRegions,
    selected: impl IntoIterator<Item = &'a SketchProfileRegion>,
) -> Option<Vec<SketchRegion>> {
    selected
        .into_iter()
        .map(|region| match region {
            SketchProfileRegion::Loops { loops } => loop_region(sketch, loops),
            SketchProfileRegion::Trimmed {
                outer_boundary,
                hole_boundaries,
            } => trimmed.region(entities, &sketch.id, outer_boundary, hole_boundaries),
        })
        .collect()
}

/// The region that whole loops of `sketch` bound.
fn loop_region(sketch: &Sketch, loops: &SketchProfileLoops) -> Option<SketchRegion> {
    let ring = |index: u32| ring(sketch, usize::try_from(index).ok()?);
    Some(SketchRegion {
        outer: ring(loops.outer())?,
        holes: loops
            .holes()
            .iter()
            .map(|index| ring(*index))
            .collect::<Option<_>>()?,
    })
}

fn ring(sketch: &Sketch, index: usize) -> Option<Vec<BoundaryUse>> {
    let ring = sketch.profiles.get(index)?;
    let uses = ring
        .iter()
        .map(|usage| BoundaryUse::whole(usage.entity.clone()));
    Some(uses.collect())
}

fn nested_regions(
    sketch: &Sketch,
    entities: &[SketchEntity],
    selected: &[u32],
    tolerance: f64,
) -> Option<Vec<SketchRegion>> {
    let covered = |entity: &SketchEntity| {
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
    };
    if !entities.iter().all(covered) {
        return None;
    }
    let nesting = crate::design::geometry::profile_nesting(sketch, entities, tolerance)?;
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
            })
        })
        .collect()
}

#[cfg(test)]
mod tests;
