// SPDX-License-Identifier: Apache-2.0
//! Resolve extrude profile selections against sketch regions.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use crate::design::extrusions::Extrusion;
use crate::design::feature_project::sweep_loft::spatial_sketch_entity_endpoints;
use crate::design::profiles::PathCurves;
use crate::design::revolutions::Revolution;
use crate::design::scope_histories::ScopeHistories;
use crate::design::scope_members::Operands;
use crate::design::sketch_curves::{CurveName, SketchCurveIndex};
use crate::design::sketches::{SketchEntity, SketchGeometry, SpatialSketchGeometry};
use cadmpeg_core::bytes::take_at;
use cadmpeg_core::container::ContainerRole;
use cadmpeg_f3d_native::records::feature::extrude::profile_places::DesignProfilePlaces;
use cadmpeg_f3d_native::records::feature::extrude::DesignExtrudeOperation;
use cadmpeg_ir::design::ops::sketch::PlanarCurve;
use cadmpeg_ir::design::regions::chains::{chains, Chain};
use cadmpeg_ir::numeric::planar::segment::point_chord_distance;
use cadmpeg_ir::numeric::planar::{encloses, merged_bounds, point_in_box, same_circle};

use crate::container::ContainerScan;
use crate::design::decode::operands::sketch_profiles::{
    composable_sketch_profiles, parse_sketch_profile, profile_flags_assumption_loss,
    profile_member_kind_assumption_loss,
};
use crate::design::geometry::counted_incidence::leaves_out_pieces;
use crate::design::geometry::entity_positions::EntityPositions;
use crate::design::geometry::profile_notes::ProfileNotes;
use crate::design::geometry::{
    any_curve_passes, arrangement_region_containing_points, point_on_sketch_curve,
    profile_loops_are_independent, region_containing_points, sketch_entity_endpoints,
    ProfileGeometryWork,
};
use crate::design::scope_members::ScopeGroups;
use cadmpeg_core::decode::{index_from_u32, DecodeContext};
use cadmpeg_core::CodecError;
use cadmpeg_f3d_native::history_records::fast_map::{FastMap, FastSet};
use cadmpeg_f3d_native::history_records::keyed_rows::KeyedRows;
use cadmpeg_f3d_native::history_records::state_index::{
    StateRows as StateIndex, StateRowsStore as StateIndexStore,
};
use cadmpeg_f3d_native::history_records::states::{histories_of_scope, unique_history_state};
use cadmpeg_f3d_native::ids::native_stream;

use crate::design::decode::operands::face_sources::OperandHeaderIndex;
use cadmpeg_f3d_native::records::feature::scope_layout::sole;
use cadmpeg_f3d_native::records::{
    entity_header::DesignEntityHeader,
    feature::scope::DesignParameterScope,
    sketch_geometry::SketchCurveIdentity,
    sketch_placement::DesignSketchPlacement,
    sketch_relations::SketchRelationOperand,
    topology::{
        construction::DesignConstructionOperandGroup,
        entity_selection::DesignEntitySelectionOperand,
        extrude_selection::{
            DesignExtrudeSelectionGroup, DesignExtrudeSelectionMember, DesignOperandRole,
        },
        sketch_profile::{
            DesignSketchProfileOperand, DesignSketchProfileRegionMember,
            DesignSketchProfileRegionSelection,
        },
    },
};
use cadmpeg_ir::math::point_grid::PointGrid;
use cadmpeg_ir::math::{Point2, Point3, Vector3};
use cap_regions::material::lone_regions::LoneRegions;
use cap_regions::material::{ChangedRegions, Undecided};
use picked_loops::{
    loops_of_curves, loops_using, member_run, only_loop, picked_curve, sole_loop, ProfileLoop,
};
use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex};

struct CachedFacePoints {
    state: Arc<StateIndex>,
    stated: Mutex<FastMap<i64, Vec<Point3>>>,
}

impl CachedFacePoints {
    fn new(state: Arc<StateIndex>) -> Self {
        Self {
            state,
            stated: Mutex::new(FastMap::default()),
        }
    }

    fn stated_many(&self, faces: &[i64]) -> Vec<Point3> {
        let mut cache = self
            .stated
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let mut out = Vec::new();
        for &face in faces {
            let points = cache
                .entry(face)
                .or_insert_with(|| self.state.stated_face_points(face));
            for &pt in points.iter() {
                if !out.contains(&pt) {
                    out.push(pt);
                }
            }
        }
        out
    }
}

struct FacePointsCache<'a> {
    store: &'a StateIndexStore,
    by_state: Mutex<FastMap<(usize, i64), Arc<CachedFacePoints>>>,
}

impl<'a> FacePointsCache<'a> {
    fn new(store: &'a StateIndexStore) -> Self {
        Self {
            store,
            by_state: Mutex::new(FastMap::default()),
        }
    }

    fn state_for(
        &self,
        history: &cadmpeg_f3d_native::history_records::AsmHistory,
        state: &cadmpeg_f3d_native::history_records::AsmDeltaState,
    ) -> Option<Arc<StateIndex>> {
        self.store.get(history, state)
    }

    fn for_state(
        &self,
        history: &cadmpeg_f3d_native::history_records::AsmHistory,
        state: &cadmpeg_f3d_native::history_records::AsmDeltaState,
    ) -> Option<Arc<CachedFacePoints>> {
        let key = (std::ptr::from_ref(history).addr(), state.state_id);
        let mut map = self
            .by_state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some(entry) = map.get(&key) {
            return Some(Arc::clone(entry));
        }
        let cached = Arc::new(CachedFacePoints::new(self.store.get(history, state)?));
        map.insert(key, Arc::clone(&cached));
        Some(cached)
    }
}

struct ExtrudeFastIndex<'a> {
    groups_by_scope: FastMap<(&'a str, u32), Vec<&'a DesignExtrudeSelectionGroup>>,
    sketches_by_id: FastMap<&'a str, &'a crate::design::sketches::Sketch>,
    curves: SketchCurveIndex<'a>,
    entities_by_sketch_id: FastMap<
        (
            &'a cadmpeg_ir::design::ids::SketchId,
            &'a cadmpeg_ir::design::ids::SketchEntityId,
        ),
        Option<&'a crate::design::sketches::SketchEntity>,
    >,
    entities_count_by_sketch: FastMap<&'a str, usize>,
    face_points: FacePointsCache<'a>,
}

use std::hash::BuildHasherDefault;

impl<'a> ExtrudeFastIndex<'a> {
    fn build(
        inputs: &ExtrudeBindInputs<'a>,
        state_indexes: &'a StateIndexStore,
    ) -> Result<Self, CodecError> {
        let mut groups_by_scope: FastMap<(&'a str, u32), Vec<&'a DesignExtrudeSelectionGroup>> =
            FastMap::with_capacity_and_hasher(inputs.groups.len(), BuildHasherDefault::default());
        for group in inputs.groups {
            if let Some(stream) = native_stream(&group.id) {
                groups_by_scope
                    .entry((stream, group.scope_record_index))
                    .or_default()
                    .push(group);
            }
        }
        for matched in groups_by_scope.values_mut() {
            matched.sort_by_key(|group| group.scope_reference_ordinal);
        }
        let mut sketches_by_id: FastMap<&'a str, &'a crate::design::sketches::Sketch> =
            FastMap::with_capacity_and_hasher(inputs.sketches.len(), BuildHasherDefault::default());
        for sketch in inputs.sketches {
            sketches_by_id.entry(sketch.id.as_str()).or_insert(sketch);
        }
        let mut entities_by_sketch_id: FastMap<
            (
                &'a cadmpeg_ir::design::ids::SketchId,
                &'a cadmpeg_ir::design::ids::SketchEntityId,
            ),
            Option<&'a crate::design::sketches::SketchEntity>,
        > = FastMap::with_capacity_and_hasher(
            inputs.curve_resolution.paths.sketch_entities.len(),
            BuildHasherDefault::default(),
        );
        let mut entities_count_by_sketch: FastMap<&'a str, usize> =
            FastMap::with_capacity_and_hasher(inputs.sketches.len(), BuildHasherDefault::default());
        for entity in inputs.curve_resolution.paths.sketch_entities {
            cadmpeg_core::decode::insert_unique(
                &mut entities_by_sketch_id,
                (&entity.sketch, entity.id()),
                entity,
            );
            let count = entities_count_by_sketch
                .entry(entity.sketch.as_str())
                .or_default();
            *count = count
                .checked_add(1_usize)
                .ok_or_else(|| CodecError::malformed("sketch entity count overflows usize"))?;
        }
        Ok(Self {
            groups_by_scope,
            sketches_by_id,
            curves: SketchCurveIndex::with_owners_for_slice(
                inputs.curve_resolution.paths.curve_identities,
            ),
            entities_by_sketch_id,
            entities_count_by_sketch,
            face_points: FacePointsCache::new(state_indexes),
        })
    }

    fn sketch_weight(&self, extrusion: &Extrusion<'_>) -> usize {
        use crate::design::profiles::{PlanarProfileRef, ProfileRef};
        if let ProfileRef::Planar(
            PlanarProfileRef::Sketch(sketch)
            | PlanarProfileRef::SketchProfiles { sketch, .. }
            | PlanarProfileRef::SketchRegions { sketch, .. }
            | PlanarProfileRef::SketchEntities { sketch, .. }
            | PlanarProfileRef::SketchSelection { sketch, .. },
        ) = &extrusion.profile
        {
            return self
                .entities_count_by_sketch
                .get(sketch.as_str())
                .copied()
                .unwrap_or(0);
        }
        0
    }
}

pub(crate) mod absent_curves;
pub(crate) mod cap_regions;
mod compact_members;
mod crossing_loops;
pub(crate) mod ellipse_rings;
pub(crate) mod face_profile_sets;
mod group_union;
mod in_plane_regions;
mod loft_section_face;
pub(crate) mod named_curves;
mod own_rings;
mod picked_loops;
mod region_members;
mod region_outline;
mod ring_names;
pub(crate) mod separate_operands;
mod spatial_regions;
mod stored_loop_cap;
mod stored_rings;
mod sweep_curves;
mod sweep_spatial;
mod text_picks;
mod transition_check;
mod turned_profile;
use transition_check::{Checked, ShownBy};

#[derive(Clone, Copy)]
pub(crate) struct ExtrudeProfileResolution<'a> {
    pub(crate) entities: &'a [crate::design::sketches::SketchEntity],
    pub(crate) spatial_sketches: &'a [crate::design::sketches::SpatialSketch],
    pub(crate) spatial_entities: &'a [crate::design::sketches::SpatialSketchEntity],
    pub(crate) histories: &'a [cadmpeg_f3d_native::history_records::AsmHistory],
    pub(crate) scope_histories: &'a ScopeHistories,
    pub(crate) linear_tolerance: f64,
    pub(crate) angular_tolerance: f64,
    pub(crate) profile_work: &'a ProfileGeometryWork,
    pub(crate) ctx: &'a DecodeContext<'a>,
}

#[derive(Clone, Copy)]
pub(in crate::design) struct ScopedExtrudeProfileResolution<'a> {
    entities: &'a [crate::design::sketches::SketchEntity],
    spatial_entities: &'a [crate::design::sketches::SpatialSketchEntity],
    histories: &'a [cadmpeg_f3d_native::history_records::AsmHistory],
    linear_tolerance: f64,
    angular_tolerance: f64,
    profile_work: &'a ProfileGeometryWork,
    ctx: &'a DecodeContext<'a>,
}

impl<'a> ExtrudeProfileResolution<'a> {
    pub(super) fn scoped(
        self,
        histories: &'a [cadmpeg_f3d_native::history_records::AsmHistory],
    ) -> ScopedExtrudeProfileResolution<'a> {
        ScopedExtrudeProfileResolution {
            entities: self.entities,
            spatial_entities: self.spatial_entities,
            histories,
            linear_tolerance: self.linear_tolerance,
            angular_tolerance: self.angular_tolerance,
            profile_work: self.profile_work,
            ctx: self.ctx,
        }
    }
}

pub(crate) struct SketchCurveSelectionResolution<'a> {
    pub(crate) groups: &'a ScopeGroups<'a>,
    pub(crate) paths: EntitySelectionPathResolution<'a>,
}

#[derive(Clone, Copy)]
pub(crate) struct EntitySelectionPathResolution<'a> {
    pub(crate) operands: &'a Operands<'a, DesignEntitySelectionOperand>,
    pub(crate) profile_curves: &'a [cadmpeg_f3d_native::records::topology::entity_selection::DesignProfileCurveSelection],
    pub(crate) placements: &'a [DesignSketchPlacement],
    pub(crate) curve_identities: &'a [SketchCurveIdentity],
    pub(crate) sketches: &'a [crate::design::sketches::Sketch],
    pub(crate) sketch_entities: &'a [crate::design::sketches::SketchEntity],
    pub(crate) spatial_sketches: &'a [crate::design::sketches::SpatialSketch],
    pub(crate) spatial_sketch_entities: &'a [crate::design::sketches::SpatialSketchEntity],
}

pub(crate) fn bind_extrude_profile_selections(
    extrusions: &mut [Extrusion<'_>],
    inputs: &ExtrudeBindInputs<'_>,
    state_indexes: &StateIndexStore,
) -> Result<Vec<cadmpeg_ir::report::loss::LossNote>, CodecError> {
    if extrusions.is_empty() {
        return Ok(Vec::new());
    }
    let mut losses = Vec::new();
    let fast = ExtrudeFastIndex::build(inputs, state_indexes)?;
    let _active_curves = fast.curves.install_active();
    inputs.resolution.profile_work.sharing_arrangements(
        inputs.sketches,
        inputs.resolution.entities,
        || {
            let ExtrudeBindInputs {
                groups,
                members,
                sketches,
                curve_resolution,
                resolution,
            } = *inputs;
            let ExtrudeProfileResolution {
                entities,
                spatial_sketches,
                spatial_entities,
                histories,
                scope_histories,
                linear_tolerance,
                angular_tolerance,
                profile_work,
                ctx,
            } = resolution;
            let extrusion_keys: Vec<(Option<usize>, Option<usize>)> = if extrusions.len() >= 2 {
                let history_indices: cadmpeg_f3d_native::history_records::fast_map::FastMap<
                    &str,
                    usize,
                > = histories
                    .iter()
                    .enumerate()
                    .map(|(i, history)| (history.id.as_str(), i))
                    .collect();
                let history_ranks: Vec<
                    cadmpeg_f3d_native::history_records::fast_map::FastMap<i64, usize>,
                > = histories
                    .iter()
                    .map(|history| {
                        let Some(order) = history.states_oldest_first() else {
                            return cadmpeg_f3d_native::history_records::fast_map::FastMap::default(
                            );
                        };
                        order
                            .into_iter()
                            .enumerate()
                            .map(|(rank, state_idx)| (history.states()[state_idx].state_id, rank))
                            .collect()
                    })
                    .collect();
                extrusions
                    .iter()
                    .map(|extrusion| {
                        let h = scope_histories
                            .of(&extrusion.scope.id)
                            .and_then(|id| history_indices.get(id).copied());
                        let r = match (h, extrusion.scope.history_state_id()) {
                            (Some(h_idx), Some(state_id)) => {
                                history_ranks[h_idx].get(&state_id).copied()
                            }
                            _ => None,
                        };
                        (h, r)
                    })
                    .collect()
            } else {
                Vec::new()
            };
            let mut done = 0_usize;
            let mut ahead: usize = 2_usize;
            let mut limit: Option<usize> = None;
            while done < extrusions.len() {
                let start = done;
                let base_workers = cadmpeg_core::parallelism();
                let remaining = extrusions.len().checked_sub(done).ok_or_else(|| {
                    CodecError::malformed("extrusion cursor exceeds extrusion count")
                })?;
                let workers = base_workers.min(remaining);
                if workers < 2 {
                    break;
                }
                let mut end = done;
                if let Some(forks) = profile_work.forks(workers) {
                    end = ahead
                        .min(8_usize)
                        .checked_mul(workers)
                        .map(|window| limit.map_or(window, |limit| window.min(limit)))
                        .and_then(|window| done.checked_add(window))
                        .map_or(extrusions.len(), |end| end.min(extrusions.len()));
                    let mut order: Vec<usize> = (done..end).collect();
                    order.sort_by_key(|&idx| {
                        let weight = fast.sketch_weight(&extrusions[idx]);
                        let is_heavy = weight >= 64;
                        let (h_idx, rank) = extrusion_keys[idx];
                        let h_rank_key = if is_heavy {
                            (false, None, false, None)
                        } else {
                            (h_idx.is_none(), h_idx, rank.is_none(), rank)
                        };
                        (!is_heavy, h_rank_key, std::cmp::Reverse(weight), idx)
                    });
                    let results = ctx.fork_each(workers, &order, |ctx, &idx| {
                        let _active_curves = fast.curves.install_active();
                        let local = forks.local();
                        let mut extrusion = extrusions[idx].clone();
                        let mut notes = Vec::new();
                        let inputs = ExtrudeBindInputs {
                            groups,
                            members,
                            sketches,
                            curve_resolution,
                            resolution: ExtrudeProfileResolution {
                                entities,
                                spatial_sketches,
                                spatial_entities,
                                histories,
                                scope_histories,
                                linear_tolerance,
                                angular_tolerance,
                                profile_work: &local,
                                ctx,
                            },
                        };
                        bind_one_extrude_profile_selection_indexed(
                            &mut extrusion,
                            &inputs,
                            Some(&fast),
                            &mut notes,
                        )
                        .ok()?;
                        Some(((extrusion, notes), local.completed(&forks)?))
                    });
                    let mut ordered_results: Vec<Option<_>> = (done..end).map(|_| None).collect();
                    for (&idx, result) in order.iter().zip(results) {
                        let offset = idx.checked_sub(done).ok_or_else(|| {
                            CodecError::malformed("extrusion index precedes batch start")
                        })?;
                        let slot = ordered_results.get_mut(offset).ok_or_else(|| {
                            CodecError::malformed("extrusion index exceeds batch window")
                        })?;
                        *slot = Some(result);
                    }
                    for slot in ordered_results {
                        let Some((extrusion, notes)) = profile_work.commit_fork(ctx, slot) else {
                            break;
                        };
                        extrusions[done] = extrusion;
                        done = done.checked_add(1_usize).ok_or_else(|| {
                            CodecError::malformed("extrusion cursor overflows usize")
                        })?;
                        losses.extend(notes);
                    }
                }
                if done > start && done == end {
                    ahead = ahead
                        .checked_mul(2_usize)
                        .map_or(extrusions.len(), |doubled| doubled.min(extrusions.len()));
                    limit = limit.and_then(|limit| limit.checked_mul(2_usize));
                    continue;
                }
                if end > start {
                    let progressed = done
                        .checked_sub(start)
                        .and_then(|count| count.checked_add(1_usize))
                        .ok_or_else(|| {
                            CodecError::malformed("extrusion batch progress overflows usize")
                        })?;
                    limit = Some(progressed.max(2_usize));
                }
                ahead = 2_usize;
                let end = done
                    .checked_add(1_usize)
                    .map_or(extrusions.len(), |next| extrusions.len().min(next));
                for extrusion in &mut extrusions[done..end] {
                    bind_one_extrude_profile_selection_indexed(
                        extrusion,
                        inputs,
                        Some(&fast),
                        &mut losses,
                    )?;
                }
                done = end;
            }
            for extrusion in &mut extrusions[done..] {
                bind_one_extrude_profile_selection_indexed(
                    extrusion,
                    inputs,
                    Some(&fast),
                    &mut losses,
                )?;
            }
            Ok::<(), CodecError>(())
        },
    )?;
    in_plane_regions::bind(extrusions, inputs, &fast.curves, &mut losses)?;
    Ok(losses)
}

pub(crate) struct ExtrudeBindInputs<'a> {
    pub(crate) groups: &'a [DesignExtrudeSelectionGroup],
    pub(crate) members: &'a [DesignExtrudeSelectionMember],
    pub(crate) sketches: &'a [crate::design::sketches::Sketch],
    pub(crate) curve_resolution: &'a SketchCurveSelectionResolution<'a>,
    pub(crate) resolution: ExtrudeProfileResolution<'a>,
}

fn divide_loop_regions(
    profile: &mut crate::design::profiles::ProfileRef,
    sketches: &[crate::design::sketches::Sketch],
    resolution: &ExtrudeProfileResolution<'_>,
    fast: Option<&ExtrudeFastIndex<'_>>,
    feature_id: &str,
    losses: &mut Vec<cadmpeg_ir::report::loss::LossNote>,
) -> Option<crate::design::profiles::PlanarProfileRef> {
    use crate::design::geometry::loop_nesting::{atomic_loop_regions, LoopDivision};
    use crate::design::profiles::{PlanarProfileRef, ProfileRef};
    let ProfileRef::Planar(PlanarProfileRef::SketchRegions { sketch, regions }) = profile else {
        return None;
    };
    let source = sketch_by_id(sketches, fast, sketch.as_str())?;
    let atomic = match atomic_loop_regions(
        source,
        resolution.entities,
        regions,
        resolution.linear_tolerance,
        resolution.profile_work,
    ) {
        LoopDivision::Divided(atomic) => atomic,
        LoopDivision::Unchanged => return None,
        LoopDivision::Refused => {
            losses.push(
                crate::loss::F3dLossCode::FeatureProfileRegionDivisionSkipped.note(format!(
                    "Feature {feature_id} keeps its whole-loop region undivided because a loop meets itself or an unlooped sketch curve enters its interior."
                )),
            );
            return None;
        }
    };
    let atomic = atomic.try_into().ok()?;
    let regions = std::mem::replace(regions, atomic);
    Some(PlanarProfileRef::SketchRegions {
        sketch: sketch.clone(),
        regions,
    })
}

fn own_ring_profile(
    scope: &DesignParameterScope,
    outlines: bool,
    selection: &SketchCurveSelectionResolution<'_>,
    resolution: &ExtrudeProfileResolution<'_>,
    coincident: own_rings::Coincident,
    curves: &SketchCurveIndex<'_>,
) -> Result<Option<crate::design::profiles::PlanarProfileRef>, CodecError> {
    let work = resolution.profile_work.with_isolated_flags();
    let histories = histories_of_scope(
        resolution.scope_histories.of(&scope.id),
        resolution.histories,
    );
    let scoped = ExtrudeProfileResolution {
        profile_work: &work,
        ..*resolution
    }
    .scoped(histories);
    let own = if outlines {
        absent_curves::from_outlines(scope, selection, scoped, coincident, curves)?
    } else {
        own_rings::of_extrude(scope, selection, scoped, coincident)?
    };
    resolution.profile_work.note_skips_of(&work);
    if own.is_some() && work.assumed().holds(ProfileNotes::COINCIDENT) {
        resolution.profile_work.note(ProfileNotes::COINCIDENT);
    }
    if own.is_some() && work.assumed().holds(ProfileNotes::COINCIDENT_CIRCLE_PIECE) {
        resolution
            .profile_work
            .note(ProfileNotes::COINCIDENT_CIRCLE_PIECE);
    }
    Ok(own)
}

/// The regions over which a stored step changes material.
struct ChangedMaterial {
    shown: ChangedRegions,
    contradicts_rings: bool,
}

/// The regions over which the stored step of `scope` changes material. The
/// stored rings can contradict them only for a new body, which shows its
/// whole profile.
fn changed_material_profile(
    scope: &DesignParameterScope,
    sketch: Option<&crate::design::sketches::Sketch>,
    (travel, undecided): (&crate::design::extrude_travel::ExtrudeTravel, Undecided),
    selection: &SketchCurveSelectionResolution<'_>,
    resolution: &ExtrudeProfileResolution<'_>,
    curves: &SketchCurveIndex<'_>,
) -> Result<Option<ChangedMaterial>, CodecError> {
    let histories = histories_of_scope(
        resolution.scope_histories.of(&scope.id),
        resolution.histories,
    );
    let states = scope.history_state_id().zip(
        cadmpeg_f3d_native::history_records::states::effective_scope_previous_history_state_id(
            scope, histories,
        ),
    );
    let (Some(sketch), Some(states)) = (sketch, states) else {
        return Ok(None);
    };
    let scoped = resolution.scoped(histories);
    let names = ring_names::RingNames::of_extrude(scope, sketch, selection, scoped, curves);
    let rings = (names.as_ref(), undecided);
    let shown = cap_regions::material::changed_regions(sketch, scoped, states, travel, rings)?;
    if let Some(mut shown) = shown {
        let operand = scope
            .extrude_profile()
            .filter(|operand| operand.planar_region_selection().is_some());
        let shown_by = if shown.uses_names() {
            ShownBy::MaterialAndNames
        } else {
            ShownBy::Material
        };
        let checked = transition_check::of_extrude(
            &shown.profile,
            operand,
            scope,
            sketch,
            (selection, shown_by),
            scoped,
        )?;
        let contradicts_rings = match checked {
            Checked::Agrees => false,
            Checked::Assumed(assumed) if assumed == shown.profile => false,
            Checked::Edited(assumed, edits) if assumed == shown.profile => {
                shown.edits = edits;
                false
            }
            Checked::Refused
                if travel.operation == DesignExtrudeOperation::NewBody && !shown.uses_names() =>
            {
                true
            }
            Checked::Assumed(_)
            | Checked::Edited(..)
            | Checked::Stored(_)
            | Checked::Refused
            | Checked::Unread => return Ok(None),
        };
        if shown.is_claimed && !shown.edits.left {
            return Ok(None);
        }
        return Ok(Some(ChangedMaterial {
            shown,
            contradicts_rings,
        }));
    }
    Ok(None)
}

/// Whether the material that the stored step of `scope` changes shows that
/// `profile` is the whole profile. The material decides every region of the
/// Sketch and changes the area of `profile`. A new body shows each picked part.
/// A Join or a Cut can change nothing over a part whose ring lost every curve.
fn changed_material_shows_whole(
    profile: &crate::design::profiles::ProfileRef,
    scope: &DesignParameterScope,
    sketch: Option<&crate::design::sketches::Sketch>,
    travel: &crate::design::extrude_travel::ExtrudeTravel,
    selection: &SketchCurveSelectionResolution<'_>,
    resolution: &ExtrudeProfileResolution<'_>,
    curves: &SketchCurveIndex<'_>,
) -> Result<bool, CodecError> {
    let (crate::design::profiles::ProfileRef::Planar(stated), Some(sketch)) = (profile, sketch)
    else {
        return Ok(false);
    };
    let work = resolution.profile_work.with_isolated_flags();
    let isolated = ExtrudeProfileResolution {
        profile_work: &work,
        ..*resolution
    };
    let changed = changed_material_profile(
        scope,
        Some(sketch),
        (travel, Undecided::Refused),
        selection,
        &isolated,
        curves,
    )?;
    let Some(changed) = changed.filter(|changed| {
        !changed.contradicts_rings
            && !changed.shown.uses_names()
            && changed.shown.edits == transition_check::OutlineEdits::default()
    }) else {
        return Ok(false);
    };
    let histories = histories_of_scope(isolated.scope_histories.of(&scope.id), isolated.histories);
    let scoped = isolated.scoped(histories);
    if travel.operation != DesignExtrudeOperation::NewBody
        && !transition_check::holds_each_exterior(scope, sketch, selection, scoped)?
    {
        return Ok(false);
    }
    transition_check::same_regions(stated, &changed.shown.profile, sketch, scoped)
}

/// The regions that the stored step of a Cut or a Join changes, for stored rings
/// that name curves that `sketch` does not hold. `None` when the step does not
/// explain its whole change by these regions, or when the rings pick a part that
/// it leaves.
fn lone_changed_regions(
    scope: &DesignParameterScope,
    sketch: &crate::design::sketches::Sketch,
    travel: &crate::design::extrude_travel::ExtrudeTravel,
    selection: &SketchCurveSelectionResolution<'_>,
    resolution: &ExtrudeProfileResolution<'_>,
) -> Result<Option<LoneRegions>, CodecError> {
    let histories = histories_of_scope(
        resolution.scope_histories.of(&scope.id),
        resolution.histories,
    );
    let Some(states) = states_of_scope(scope, histories) else {
        return Ok(None);
    };
    let scoped = resolution.scoped(histories);
    let Some(shown) =
        cap_regions::material::lone_regions::changed_regions_alone(sketch, scoped, states, travel)?
    else {
        return Ok(None);
    };
    let left = (shown.left_points.as_slice(), &shown.left_curves);
    let picks_left = transition_check::picks_left_part(scope, sketch, selection, left, scoped)?;
    Ok((picks_left == Some(false)).then_some(shown))
}

/// The loss of a profile of [`lone_changed_regions`].
fn lone_regions_loss(
    feature_id: &cadmpeg_ir::design::ids::FeatureId,
    idle: usize,
    absent: &crate::design::extrusions::AbsentProfileCurves,
) -> cadmpeg_ir::report::loss::LossNote {
    let others = if idle == 0 {
        "over every other region of its Sketch the step leaves material or air in its reach"
            .to_owned()
    } else {
        format!("{idle} further region(s) of its Sketch, over which the step changes nothing, are assumed to be no part of it, although any of them can have been picked without an effect on the body, also one that a stored ring closes around")
    };
    crate::loss::F3dLossCode::FeatureProfileTransitionRegionAssumed
        .note(format!(
            "Feature {feature_id} takes as its whole profile the regions over which its stored step changes material; its stored rings cannot be compared with them, because they name the curve identities {:?}, which its Sketch does not hold; {others} (DR-4294).",
            absent.identities
        ))
        .with_entity(feature_id.as_str())
}

/// Whether the changed material states the profile against its stored rings. It
/// does not when the Sketch is in another component than the Extrude.
fn states_profile(changed: &ChangedMaterial, is_placed: bool) -> bool {
    !changed.contradicts_rings || !is_placed
}

/// The loss of a profile that the changed material shows.
fn changed_material_loss(
    feature_id: &cadmpeg_ir::design::ids::FeatureId,
    changed: &ChangedMaterial,
    undecided: Undecided,
) -> cadmpeg_ir::report::loss::LossNote {
    let rings = if changed.contradicts_rings {
        "the stored rings contradict them or cannot be compared with them, and a new body shows its whole profile"
    } else {
        outline_edits_text(changed.shown.edits)
    };
    let ChangedRegions {
        ruled_out, taken, ..
    } = changed.shown;
    let others = if undecided == Undecided::Assumed {
        format!("{taken} further region(s) of its Sketch, over which the step has nothing to change, are assumed to be a part of it, because its stored rings name a side of each with the area on the side of the region, and {ruled_out} are assumed to be no part of it; its stored rings do not decide each of them")
    } else if taken > 0 {
        format!("{taken} further region(s) of its Sketch, over which the step has nothing to change, are assumed to be a part of it, because its stored rings run around more than half of each, and {ruled_out} are not")
    } else if ruled_out == 0 {
        "over every other region of its Sketch the step leaves material or air in its reach"
            .to_owned()
    } else {
        format!("{ruled_out} further region(s) of its Sketch, over which the step has nothing to change, are assumed to be no part of it, because its stored rings name no curve on a side of each that is older than a named curve")
    };
    crate::loss::F3dLossCode::FeatureProfileTransitionRegionAssumed
        .note(format!("Feature {feature_id} takes its profile from the regions over which its stored step changes material; {others}; {rings} (DR-4294)."))
        .with_entity(feature_id.as_str())
}

/// What the loss of a profile that the changed material shows says about its
/// stored rings.
fn outline_edits_text(edits: transition_check::OutlineEdits) -> &'static str {
    match (edits.rejoined, edits.left) {
        (false, false) => "no stored ring contradicts them",
        (true, false) => "the outline runs along curves that no stored ring names only between curves of one ring that no longer meet",
        (false, true) => "each curve of a stored exterior ring that is off the outline is assumed to have left its ring in a later edit of the Sketch",
        (true, true) => "the outline runs along curves that no stored ring names only between curves of one ring that no longer meet, and each curve of a stored exterior ring that is off the outline is assumed to have left its ring in a later edit of the Sketch",
    }
}

/// The losses of a profile that is read from its stored rings with the
/// assumptions of `coincident`.
fn own_ring_losses(
    feature_id: &cadmpeg_ir::design::ids::FeatureId,
    coincident: own_rings::Coincident,
    contradiction: &str,
) -> Vec<cadmpeg_ir::report::loss::LossNote> {
    let mut losses = Vec::new();
    if matches!(
        coincident,
        own_rings::Coincident::AssumedWithLengthenedLines
    ) {
        losses.push(crate::loss::F3dLossCode::FeatureProfileLengthenedLineAssumed.note(
            format!("Feature {feature_id} takes its profile from its stored rings, of which a line has more pieces now than the rings count; each further piece is taken as a later extension of the line past a corner of its ring (DR-4294).{contradiction}")
        ).with_entity(feature_id.as_str()));
    }
    if coincident.lines_against_flags() {
        losses.push(crate::loss::F3dLossCode::FeatureProfileLineDirectionAssumed.note(
            format!("Feature {feature_id} takes its profile from its stored rings; the traversal flags of some lines run against the loops that the rings close and are not used (DR-124).{contradiction}")
        ).with_entity(feature_id.as_str()));
    }
    if coincident.changed_curves() {
        losses.push(crate::loss::F3dLossCode::FeatureProfileChangedCurveAssumed.note(
            format!("Feature {feature_id} takes its profile from its stored rings, of which some curves have another number of pieces now than the rings count; the profile is the only area that the rings close when each of these curves bounds it with pieces of today or not at all, and none of these curves divides it (DR-4294).{contradiction}")
        ).with_entity(feature_id.as_str()));
    }
    losses
}

fn native_profile_reason(
    profile: &crate::design::profiles::ProfileRef,
    scope: &DesignParameterScope,
    sketches: &[crate::design::sketches::Sketch],
    (curves, entities): (
        &[SketchCurveIdentity],
        &[crate::design::sketches::SketchEntity],
    ),
) -> Option<String> {
    use crate::design::profiles::{PlanarProfileRef, ProfileRef};
    let ProfileRef::Planar(planar) = profile else {
        return None;
    };
    match planar {
        PlanarProfileRef::SketchSelection { sketch, .. } => {
            let held = sketch_by_id(sketches, None, sketch.as_str())?;
            let operand = scope
                .extrude_profile()
                .filter(|operand| operand.planar_region_selection().is_some());
            Some(match operand.zip(native_stream(&scope.id)) {
                Some((operand, stream)) => {
                    unresolved_region_reason(stream, operand, held, curves, entities)
                }
                None => format!(
                    "its curve selections bound no unique region of the curve arrangement of Sketch {sketch}"
                ),
            })
        }
        PlanarProfileRef::SketchProfiles { sketch, profiles } => {
            let held = sketch_by_id(sketches, None, sketch.as_str())?;
            (held.profiles.len() != 1 || profiles.as_ref() != [0]).then(|| {
                format!(
                    "it names the profile loops {:?} of Sketch {sketch} by index with no exterior flags, so no loop is stated as a hole",
                    profiles.as_ref()
                )
            })
        }
        _ => None,
    }
}

fn curve_group_reason(
    profile: &crate::design::profiles::ProfileRef,
    scope: &DesignParameterScope,
    absent: Option<&crate::design::extrusions::AbsentProfileCurves>,
    selection: &SketchCurveSelectionResolution<'_>,
) -> Option<String> {
    use crate::design::profiles::{PlanarProfileRef, ProfileRef};
    let ProfileRef::Planar(PlanarProfileRef::Native(native)) = profile else {
        return None;
    };
    let group = *selection.groups.of_scope(scope).iter().find(|group| {
        group.id == *native && selects_sketch_curves(group, selection.paths.profile_curves)
    })?;
    if let Some(absent) = absent.filter(|absent| !absent.identities.is_empty()) {
        return Some(format!(
            "its curve selections name the curve identities {:?}, which its Sketch does not hold",
            absent.identities
        ));
    }
    let stream = native_stream(&group.id)?;
    let joined = profile_curve_selection_candidates(group, stream, &selection.paths, true, false);
    let Some((sketch, curves)) = joined else {
        return Some(unjoined_group_reason(group, stream, selection).to_owned());
    };
    let construction = selection
        .paths
        .sketch_entities
        .iter()
        .filter(|entity| entity.sketch == sketch && entity.construction)
        .map(crate::design::sketches::SketchEntity::id)
        .filter(|id| curves.iter().flatten().any(|curve| curve == *id))
        .count();
    Some(if construction > 0 {
        format!(
            "its curve selections name {construction} curve(s) of Sketch {sketch} that are construction geometry"
        )
    } else if group.role() == DesignOperandRole::ROLE_0X43 {
        format!(
            "its curve selections are a surface profile on Sketch {sketch}, and no region and no open chain of curves is read from them"
        )
    } else {
        format!(
            "its curve selections bound no unique region of the curve arrangement of Sketch {sketch}"
        )
    })
}

/// Whether a stored curve selection belongs to an operand group.
pub(super) fn selection_in_group(
    selection: &cadmpeg_f3d_native::records::topology::entity_selection::DesignProfileCurveSelection,
    group: &DesignConstructionOperandGroup,
) -> bool {
    native_stream(&selection.id) == native_stream(&group.id)
        && selection.scope_record_index == group.scope_record_index
        && selection.group_record_index == group.record_index
}

/// Whether all curve selections of a group name one Sketch.
fn selections_name_one_sketch<'a>(
    selections: &[&'a cadmpeg_f3d_native::records::topology::entity_selection::DesignProfileCurveSelection],
    require_valid_layout: bool,
) -> Option<(u32, &'a str)> {
    let first = selections.first()?;
    let sketch_scope = first.sketch_scope_record_index;
    let owner_text = first.owner_text.as_str();
    selections
        .iter()
        .all(|selection| {
            (!require_valid_layout || selection.valid_layout())
                && selection.sketch_scope_record_index == sketch_scope
                && selection.owner_text == owner_text
        })
        .then_some((sketch_scope, owner_text))
}

trait HasSketchId {
    fn sketch_id(&self) -> &str;
}

impl HasSketchId for crate::design::sketches::Sketch {
    fn sketch_id(&self) -> &str {
        self.id.as_str()
    }
}

impl HasSketchId for crate::design::sketches::SpatialSketch {
    fn sketch_id(&self) -> &str {
        self.id.as_str()
    }
}

fn find_by_sketch_id<'a, T: HasSketchId>(items: &'a [T], id: &str) -> Option<&'a T> {
    items.iter().find(|item| item.sketch_id() == id)
}

fn sketch_by_id<'a>(
    sketches: &'a [crate::design::sketches::Sketch],
    fast: Option<&ExtrudeFastIndex<'a>>,
    id: &str,
) -> Option<&'a crate::design::sketches::Sketch> {
    match fast {
        Some(fast) => fast.sketches_by_id.get(id).copied(),
        None => find_by_sketch_id(sketches, id),
    }
}

fn unjoined_group_reason(
    group: &DesignConstructionOperandGroup,
    stream: &str,
    resolution: &SketchCurveSelectionResolution<'_>,
) -> &'static str {
    let selected = stored_rings::member_selections(group, resolution.paths.profile_curves);
    let Some(selected) = selected else {
        return "a member of its profile group selects no Sketch curves, and the group is read only as a whole";
    };
    if selected.is_empty() {
        return "its profile group has no member";
    }
    let Some((sketch_scope, _)) = selections_name_one_sketch(&selected, false) else {
        return "its curve selections name different Sketches";
    };
    let placements =
        selection_placements(resolution.paths.placements, stream, sketch_scope, &selected);
    let planar = placements.len() == 1
        && placements.iter().any(|placement| {
            let sketch = crate::record_ids::neutral_sketch_id(placement);
            resolution
                .paths
                .sketches
                .iter()
                .any(|held| held.id == sketch)
        });
    if planar {
        "its curve selections do not each join a curve of their Sketch"
    } else {
        "its curve selections name no single planar Sketch"
    }
}

fn unresolved_region_reason(
    stream: &str,
    profile: &DesignSketchProfileOperand,
    sketch: &crate::design::sketches::Sketch,
    curves: &[SketchCurveIdentity],
    entities: &[crate::design::sketches::SketchEntity],
) -> String {
    let absent = region_members::absent_members(stream, profile, sketch, curves, entities);
    if absent.is_empty() {
        format!(
            "its boundary rings match no unique region of the curve arrangement of Sketch {}",
            sketch.id
        )
    } else {
        format!(
            "its boundary members name the curve identities {absent:?}, which Sketch {} does not hold",
            sketch.id
        )
    }
}

/// A profile group whose members select curves of one spatial Sketch.
struct SpatialCurveGroup<'a> {
    sketch: &'a crate::design::sketches::SpatialSketch,
    placement: &'a DesignSketchPlacement,
    /// The record index of the Sketch.
    owner: u32,
    selections: Vec<
        &'a cadmpeg_f3d_native::records::topology::entity_selection::DesignProfileCurveSelection,
    >,
}

/// The spatial Sketch and the curve selections of the solid profile `group`.
/// `None` when a member selects no Sketch curves, or when the members do not
/// name one placed spatial Sketch.
fn spatial_curve_group<'a>(
    group: &DesignConstructionOperandGroup,
    resolution: &SketchCurveSelectionResolution<'a>,
) -> Option<SpatialCurveGroup<'a>> {
    if group.role() != DesignOperandRole::PROFILE {
        return None;
    }
    let stream = native_stream(&group.id)?;
    let selections = loft_curve_selections(group, resolution.paths.profile_curves)?;
    let (sketch_scope, owner_text) = selections_name_one_sketch(&selections, false)?;
    let placement = sole(
        selection_placements(
            resolution.paths.placements,
            stream,
            sketch_scope,
            &selections,
        )
        .into_iter(),
    )?;
    let owner = u32::try_from(placement.entity_id.suffix()).ok()?;
    if owner_text != owner.to_string() {
        return None;
    }
    let id = crate::record_ids::neutral_spatial_sketch_id(placement);
    let sketch = find_by_sketch_id(resolution.paths.spatial_sketches, id.as_str())?;
    Some(SpatialCurveGroup {
        sketch,
        placement,
        owner,
        selections,
    })
}

fn spatial_sketch_of<'a>(
    sketch: &cadmpeg_ir::design::ids::SketchId,
    spatial_sketches: &'a [crate::design::sketches::SpatialSketch],
) -> Option<&'a crate::design::sketches::SpatialSketch> {
    let (before, after) = sketch.as_str().split_once("f3d:model:sketch#")?;
    spatial_sketches.iter().find(|candidate| {
        candidate
            .id
            .as_str()
            .strip_prefix(before)
            .and_then(|rest| rest.strip_prefix("f3d:model:spatial-sketch#"))
            == Some(after)
    })
}

/// The profile that the new body of an Extrude shows on a Sketch of another
/// component.
fn placed_profile(
    scope: &DesignParameterScope,
    places: Option<&DesignProfilePlaces>,
    sketch: Option<&crate::design::sketches::Sketch>,
    travel: &crate::design::extrude_travel::ExtrudeTravel,
    selection: &SketchCurveSelectionResolution<'_>,
    resolution: &ExtrudeProfileResolution<'_>,
) -> Option<crate::design::profiles::PlanarProfileRef> {
    if travel.operation != DesignExtrudeOperation::NewBody {
        return None;
    }
    let (places, sketch) = places.zip(sketch)?;
    let operand = scope
        .extrude_profile()
        .filter(|operand| own_rings::operand_is_whole(scope, operand, selection))?;
    let named = region_members::exterior_curves(
        native_stream(&scope.id)?,
        operand,
        sketch,
        selection.paths.curve_identities,
        selection.paths.sketch_entities,
    )?;
    let histories = histories_of_scope(
        resolution.scope_histories.of(&scope.id),
        resolution.histories,
    );
    let states = states_of_scope(scope, histories)?;
    let work = resolution.profile_work.with_isolated_flags();
    let scoped = ExtrudeProfileResolution {
        profile_work: &work,
        ..*resolution
    }
    .scoped(histories);
    let selected =
        cap_regions::placed::new_body_regions(sketch, places, scoped, states, travel, &named);
    resolution.profile_work.note_skips_of(&work);
    selected
}

/// The state of a scope and the one before it.
fn states_of_scope(
    scope: &DesignParameterScope,
    histories: &[cadmpeg_f3d_native::history_records::AsmHistory],
) -> Option<(i64, i64)> {
    let previous =
        cadmpeg_f3d_native::history_records::states::effective_scope_previous_history_state_id(
            scope, histories,
        )?;
    Some((scope.history_state_id()?, previous))
}

/// The regions of `profile` without those that the stored step of `scope`
/// leaves, when its stored area has more regions in the Sketch of today than its
/// rings state. `None` when every region stays or the step does not decide them.
fn profile_without_left_regions(
    profile: &crate::design::profiles::ProfileRef,
    scope: &DesignParameterScope,
    sketch: Option<&crate::design::sketches::Sketch>,
    travel: &crate::design::extrude_travel::ExtrudeTravel,
    resolution: &ExtrudeProfileResolution<'_>,
) -> Result<Option<crate::design::profiles::PlanarProfileRef>, CodecError> {
    use crate::design::profiles::{PlanarProfileRef, ProfileRef};
    let (
        ProfileRef::Planar(PlanarProfileRef::SketchRegions {
            sketch: id,
            regions,
        }),
        Some(sketch),
        Some(stored),
    ) = (
        profile,
        sketch,
        scope
            .extrude_profile()
            .and_then(DesignSketchProfileOperand::planar_region_selection),
    )
    else {
        return Ok(None);
    };
    let exteriors = stored.regions.iter().filter(|ring| !ring.hole).count();
    let regions = regions.as_slice();
    if *id != sketch.id || regions.len() <= exteriors.max(stored.atomic_regions.len()) {
        return Ok(None);
    }
    let histories = histories_of_scope(
        resolution.scope_histories.of(&scope.id),
        resolution.histories,
    );
    let Some(states) = states_of_scope(scope, histories) else {
        return Ok(None);
    };
    let kept = cap_regions::material::divided::without_left_regions(
        sketch,
        regions,
        resolution.scoped(histories),
        states,
        travel,
    )?;
    Ok(kept.and_then(|kept| PlanarProfileRef::sketch_regions(sketch.id.clone(), kept).ok()))
}

/// The profile that both end sections of the new body of an Extrude show.
fn section_profile(
    scope: &DesignParameterScope,
    sketch: Option<&crate::design::sketches::Sketch>,
    travel: &crate::design::extrude_travel::ExtrudeTravel,
    selection: &SketchCurveSelectionResolution<'_>,
    resolution: &ExtrudeProfileResolution<'_>,
) -> Result<Option<crate::design::profiles::PlanarProfileRef>, CodecError> {
    if travel.operation != DesignExtrudeOperation::NewBody {
        return Ok(None);
    }
    let operand = scope
        .extrude_profile()
        .filter(|operand| own_rings::operand_is_whole(scope, operand, selection));
    let (Some(operand), Some(sketch), Some(stream)) = (operand, sketch, native_stream(&scope.id))
    else {
        return Ok(None);
    };
    let histories = histories_of_scope(
        resolution.scope_histories.of(&scope.id),
        resolution.histories,
    );
    let named = region_members::exterior_curves(
        stream,
        operand,
        sketch,
        selection.paths.curve_identities,
        selection.paths.sketch_entities,
    );
    let (Some(named), Some(states)) = (named, states_of_scope(scope, histories)) else {
        return Ok(None);
    };
    let scoped = resolution.scoped(histories);
    cap_regions::new_body::section_regions(sketch, scoped, states, travel, &named)
}

/// The profile that the caps on one plane of the travel show together for the
/// stored loops of a region selection.
fn stored_loop_profile(
    scope: &DesignParameterScope,
    sketch: Option<&crate::design::sketches::Sketch>,
    travel: &crate::design::extrude_travel::ExtrudeTravel,
    selection: &SketchCurveSelectionResolution<'_>,
    resolution: &ExtrudeProfileResolution<'_>,
) -> Result<Option<crate::design::profiles::PlanarProfileRef>, CodecError> {
    let operand = scope
        .extrude_profile()
        .filter(|operand| own_rings::operand_is_whole(scope, operand, selection));
    let (Some(operand), Some(sketch), Some(stream), Some(state), Some(offsets)) = (
        operand,
        sketch,
        native_stream(&scope.id),
        scope.history_state_id(),
        cap_regions::after_state_cap_offsets(travel),
    ) else {
        return Ok(None);
    };
    let Some(stored) = region_members::stored_loops(
        stream,
        operand,
        sketch,
        selection.paths.curve_identities,
        selection.paths.sketch_entities,
    ) else {
        return Ok(None);
    };
    let histories = histories_of_scope(
        resolution.scope_histories.of(&scope.id),
        resolution.histories,
    );
    let selected = cap_regions::stored_loop_selection(
        sketch,
        resolution.scoped(histories),
        state,
        (&offsets, travel.operation),
        &stored,
    )?;
    let Some(ResolvedProfileSelection::Regions(regions)) = selected else {
        return Ok(None);
    };
    Ok(crate::design::profiles::PlanarProfileRef::sketch_regions(sketch.id.clone(), regions).ok())
}

fn parallel_to_sketch_plane(
    sketch: &crate::design::sketches::SpatialSketch,
    profiles: &[u32],
    placement: Option<&DesignSketchPlacement>,
) -> bool {
    let Some(normal) = placement.and_then(DesignSketchPlacement::normal) else {
        return false;
    };
    profiles.iter().all(|index| {
        usize::try_from(*index)
            .ok()
            .and_then(|index| sketch.profiles.get(index))
            .is_some_and(|profile| {
                cadmpeg_ir::scalar::UnitVector3::normalized(profile.normal.into()).is_some_and(
                    |other| {
                        cadmpeg_ir::topology::parallel::directions(
                            other,
                            normal,
                            cap_regions::PARALLEL_CAP_SINE,
                        )
                        .is_some()
                    },
                )
            })
    })
}

fn spatial_profile_reason(
    profile: &crate::design::profiles::ProfileRef,
    spatial_sketches: &[crate::design::sketches::SpatialSketch],
    turned: bool,
) -> Option<String> {
    use crate::design::profiles::ProfileRef;
    match profile {
        ProfileRef::SpatialSketchProfiles { sketch, profiles } if profiles.len() > 1 => {
            Some(format!(
                "it selects the profiles {:?} of spatial Sketch {sketch}, whose loops are not known to lie apart on one plane, so their curves do not state their regions",
                profiles.as_slice()
            ))
        }
        ProfileRef::SpatialSketchSelection { sketch, .. } => {
            let held = find_by_sketch_id(spatial_sketches, sketch.as_str())?;
            Some(if turned {
                format!("its profile is not parallel to the plane of spatial Sketch {sketch}")
            } else if held.profiles.is_empty() {
                format!("no curves of spatial Sketch {sketch} bound a profile")
            } else {
                format!("its stored selection names no profile of spatial Sketch {sketch}")
            })
        }
        _ => None,
    }
}

fn bind_one_extrude_profile_selection_indexed(
    extrusion: &mut Extrusion<'_>,
    inputs: &ExtrudeBindInputs<'_>,
    fast: Option<&ExtrudeFastIndex<'_>>,
    losses: &mut Vec<cadmpeg_ir::report::loss::LossNote>,
) -> Result<(), CodecError> {
    use crate::design::profiles::{PlanarProfileRef, ProfileRef};
    let ExtrudeBindInputs {
        groups,
        members,
        sketches,
        curve_resolution,
        resolution,
    } = *inputs;
    let Extrusion {
        scope,
        feature: feature_id,
        profile,
        inferred,
        travel,
        absent_curves,
        profile_places,
        properties,
    } = extrusion;
    let fallback_curves = std::cell::OnceCell::new();
    let curves = || match fast {
        Some(fast) => &fast.curves,
        None => fallback_curves.get_or_init(|| {
            SketchCurveIndex::with_owners_for_slice(curve_resolution.paths.curve_identities)
        }),
    };
    let was_inferred = *inferred;
    let assumptions = resolution.profile_work.assumptions();
    let assumed_before_feature = resolution.profile_work.assumed();
    let inferred_before_feature = resolution.profile_work.inferred_counts();
    let counts = resolution.profile_work.counts();
    let coincident = resolution.profile_work.coincident_selections();
    let scope = *scope;
    let travel = &*travel;
    let cut = travel.operation == DesignExtrudeOperation::Cut;
    let is_to_termination = travel.sides.limited();
    let picks_text = scope
        .extrude_profile()
        .is_some_and(|operand| operand.text_record_index.is_some());
    let absent_curves = absent_curves.as_ref();
    let charged_from = losses.len();
    {
        let mut to_distance_info = None;
        let mut historical_face_sketch_info: Option<(String, String)> = None;
        let mut historical_face_offset_info: Option<f64> = None;
        let mut curved_face_note: Option<cadmpeg_ir::report::loss::LossNote> = None;
        let mut untyped_local_id_note: Option<cadmpeg_ir::report::loss::LossNote> = None;
        let mut absent_curves_read = false;
        let mut planar_source = None;
        let mut turned_profile = false;
        // Whether the curves of the profiles of the spatial Sketch state them.
        let mut curves_state_profiles = false;
        let mut transition_refused = false;
        let mut refused_regions = None;
        let mut transition_loss = None;
        let mut shown_beside_open_rings = false;
        let edit_result = (|| -> Result<(), CodecError> {
            'feature_edit: {
                let unresolved_profile_group = scope
                    .extrude_native_profiles()
                    .is_some_and(composable_sketch_profiles);
                let scoped_histories = histories_of_scope(
                    resolution.scope_histories.of(&scope.id),
                    resolution.histories,
                );
                let scoped_resolution = resolution.scoped(scoped_histories);
                let effective_previous_history_state_id =
                    cadmpeg_f3d_native::history_records::states::effective_scope_previous_history_state_id(
                        scope,
                        scoped_histories,
                    );
                let matching_groups: Vec<_> = if let Some(fast) = fast {
                    native_stream(&scope.id)
                        .and_then(|stream| fast.groups_by_scope.get(&(stream, scope.record_index)))
                        .map(Vec::as_slice)
                        .unwrap_or_default()
                        .to_vec()
                } else {
                    let mut matching_groups = Vec::new();
                    for group in groups.iter().filter(|group| {
                        native_stream(&group.id) == native_stream(&scope.id)
                            && group.scope_record_index == scope.record_index
                    }) {
                        matching_groups.push(group);
                    }
                    matching_groups.sort_by(|left, right| {
                        left.scope_reference_ordinal
                            .cmp(&right.scope_reference_ordinal)
                    });
                    matching_groups
                };
                let mut spatial_group = None;
                if let ProfileRef::Planar(PlanarProfileRef::Native(native)) = profile {
                    let typed_group = cadmpeg_f3d_native::records::feature::scope_layout::sole(
                        curve_resolution
                            .groups
                            .of_scope(scope)
                            .iter()
                            .copied()
                            .filter(|group| group.id == *native),
                    );
                    let live = typed_group.and_then(|group| {
                        live_profile_members(group, curve_resolution.paths.profile_curves)
                    });
                    for record_index in live.iter().flat_map(|live| &live.lost_members) {
                        losses.push(
                                crate::loss::F3dLossCode::FeatureProfileMemberReferenceLost.note(format!(
                                    "Feature {feature_id} profile member record {record_index}: its status record references a lost profile-reference record, and the member contributes a region only when the complete group resolves."
)).with_entity(feature_id.as_str()).with_fields([record_index.to_string()]),
                            );
                    }
                    let full_resolution = curve_resolution.paths;
                    let live_resolution = live
                        .as_ref()
                        .filter(|live| !live.group.members().is_empty())
                        .map(|live| {
                            let mut resolution = curve_resolution.paths;
                            resolution.profile_curves = &live.profile_curves;
                            (&live.group, resolution)
                        });
                    let candidates: Vec<_> = typed_group
                        .map(|group| (group, &full_resolution))
                        .into_iter()
                        .chain(
                            live_resolution
                                .as_ref()
                                .map(|(group, resolution)| (*group, resolution)),
                        )
                        .collect();
                    for &(group, path_resolution) in &candidates {
                        if let Some(selection) = resolve_entity_selection_profile_indexed(
                            group,
                            path_resolution,
                            curves(),
                        ) {
                            *profile = selection;
                            if is_to_termination {
                                if let (
                                    Some(state_id),
                                    Some(prev_state_id),
                                    ProfileRef::Planar(
                                        PlanarProfileRef::Sketch(sk_id)
                                        | PlanarProfileRef::SketchProfiles { sketch: sk_id, .. }
                                        | PlanarProfileRef::SketchRegions { sketch: sk_id, .. }
                                        | PlanarProfileRef::SketchSelection { sketch: sk_id, .. },
                                    ),
                                ) = (
                                    scope.history_state_id(),
                                    effective_previous_history_state_id,
                                    &*profile,
                                ) {
                                    if let Some(sk) = sketch_by_id(sketches, fast, sk_id.as_str()) {
                                        to_distance_info = historical_extrude_to_distance(
                                            sk,
                                            0.0,
                                            scoped_histories,
                                            state_id,
                                            prev_state_id,
                                            resolution.angular_tolerance,
                                        );
                                    }
                                }
                            }
                            break 'feature_edit;
                        }
                        if let Some(selection) = resolve_profile_curve_arrangement_regions_indexed(
                            group,
                            path_resolution,
                            curves(),
                            scoped_resolution,
                            ArrangementReading {
                                allow_assumptions: true,
                                unions: false,
                            },
                        )? {
                            *profile = selection;
                            break 'feature_edit;
                        }
                    }
                    let sketch_selected = typed_group.is_some_and(|group| {
                        selects_sketch_curves(group, curve_resolution.paths.profile_curves)
                    }) || names_absent_sketch(scope);
                    let faces = if sketch_selected {
                        None
                    } else {
                        historical_face_profile_selection(
                            &matching_groups,
                            members,
                            effective_previous_history_state_id,
                            scoped_histories,
                            &mut curved_face_note,
                            &mut untyped_local_id_note,
                        )
                    };
                    if let Some(selection) = faces {
                        *profile = ProfileRef::Planar(selection);
                    } else if let Some(states) = scope
                        .history_state_id()
                        .zip(effective_previous_history_state_id)
                    {
                        for &(group, path_resolution) in &candidates {
                            if let Some((selection, selection_losses)) = stored_loop_cap::resolve(
                                group,
                                path_resolution,
                                scoped_resolution,
                                states,
                                travel,
                            )? {
                                *profile = ProfileRef::Planar(selection);
                                *inferred |= !selection_losses.is_empty();
                                for code in selection_losses {
                                    let reading = if code == crate::loss::F3dLossCode::FeatureProfileTransitionRegionAssumed {
                                        "the certified cap leaves out a stored part that closes, which is added, or it differs from a stored part or cannot be compared with it, and stays (DR-4294)"
                                    } else {
                                        "stored profile entries use their participating intervals on the certified cap boundary"
                                    };
                                    losses.push(
                                        code.note(format!("{feature_id}: {reading}"))
                                            .with_entity(feature_id.as_str()),
                                    );
                                }
                                break 'feature_edit;
                            }
                            if let Some((selection, selection_losses)) =
                                stored_loop_cap::resolve_stale(
                                    group,
                                    path_resolution,
                                    scoped_resolution,
                                    states,
                                    travel,
                                )?
                            {
                                *profile = ProfileRef::Planar(selection);
                                *inferred |= !selection_losses.is_empty();
                                for code in selection_losses {
                                    losses.push(code.note(format!(
                                            "Feature {feature_id} uses the closed boundary of its surviving typed profile members, certified by its stored transition, with stale curve identities retained in the native selection."
)).with_entity(feature_id.as_str()));
                                }
                                break 'feature_edit;
                            }
                        }
                    }
                    if matches!(&*profile, ProfileRef::Planar(PlanarProfileRef::Native(_))) {
                        if let Some(current) = absent_curves::current_profile(
                            feature_id,
                            scope,
                            absent_curves,
                            curve_resolution,
                            scoped_resolution,
                            curves(),
                        )? {
                            *profile = ProfileRef::Planar(current.selected);
                            *inferred |= current.assumed.is_some();
                            absent_curves_read = true;
                            losses.extend(current.assumed);
                            break 'feature_edit;
                        }
                    }
                    if matches!(&*profile, ProfileRef::Planar(PlanarProfileRef::Native(_))) {
                        for &(group, path_resolution) in &candidates {
                            if let Some(selection) =
                                resolve_profile_curve_arrangement_regions_indexed(
                                    group,
                                    path_resolution,
                                    curves(),
                                    scoped_resolution,
                                    ArrangementReading {
                                        allow_assumptions: true,
                                        unions: true,
                                    },
                                )?
                            {
                                *profile = selection;
                                break 'feature_edit;
                            }
                        }
                        spatial_group = typed_group
                            .and_then(|group| spatial_curve_group(group, curve_resolution));
                    }
                }
                if let ProfileRef::Planar(PlanarProfileRef::HistoricalFaces { slots, .. }) = profile
                {
                    if let (Some(state_id), Some(prev_state_id)) = (
                        scope.history_state_id(),
                        effective_previous_history_state_id,
                    ) {
                        if let Some((sk_id, prof_indices, face_off, dist)) =
                            resolve_historical_faces_to_sketch(
                                slots,
                                sketches,
                                scoped_resolution,
                                scoped_histories,
                                state_id,
                                prev_state_id,
                                fast.map(|fast| &fast.face_points),
                            )
                        {
                            historical_face_sketch_info = Some((sk_id, prof_indices));
                            historical_face_offset_info = face_off;
                            if dist.is_some() {
                                to_distance_info = dist;
                            }
                        }
                    }
                    break 'feature_edit;
                }
                if let ProfileRef::Planar(PlanarProfileRef::Sketch(sketch_id)) = &*profile {
                    if let Some(spatial_sketch) = (!unresolved_profile_group)
                        .then(|| spatial_sketch_of(sketch_id, resolution.spatial_sketches))
                        .flatten()
                    {
                        if let Ok(selection) = ProfileRef::spatial_sketch_selection(
                            spatial_sketch.id.clone(),
                            vec![scope.id.clone()],
                        ) {
                            *profile = selection;
                        }
                    }
                }
                let spatial_sketch = match (&spatial_group, &*profile) {
                    (Some(group), _) => Some(group.sketch),
                    (None, ProfileRef::SpatialSketchSelection { sketch, .. }) => {
                        let Some(held) =
                            find_by_sketch_id(resolution.spatial_sketches, sketch.as_str())
                        else {
                            break 'feature_edit;
                        };
                        Some(held)
                    }
                    _ => None,
                };
                if let Some(spatial_sketch) = spatial_sketch {
                    let operand = scope.extrude_profile().filter(|_| spatial_group.is_none());
                    let Some(stream) = native_stream(&scope.id) else {
                        break 'feature_edit;
                    };
                    if operand.is_none() && spatial_group.is_none()
                        || spatial_sketch.profiles.is_empty()
                    {
                        break 'feature_edit;
                    }
                    let frame = spatial_regions::SpatialFrame {
                        stream,
                        operand,
                        sketch: spatial_sketch,
                        curve_identities: curve_resolution.paths.curve_identities,
                        entities: scoped_resolution.spatial_entities,
                        histories: scoped_histories,
                        state_ids: scope
                            .history_state_id()
                            .zip(effective_previous_history_state_id),
                        linear_tolerance: scoped_resolution.linear_tolerance,
                        angular_tolerance: scoped_resolution.angular_tolerance,
                    };
                    // The stored rings name curves; the members of a selection
                    // group can name selected regions instead.
                    let mut named = match &spatial_group {
                        Some(group) => {
                            let named = spatial_regions::curve_selection_profiles(
                                &frame,
                                group.owner,
                                &group.selections,
                            );
                            if named.is_none() {
                                break 'feature_edit;
                            }
                            named
                        }
                        None => spatial_regions::stored_region_profiles(&frame),
                    };
                    if named.is_none() && !matching_groups.is_empty() {
                        named = spatial_group_profiles(
                            &matching_groups,
                            members,
                            spatial_sketch,
                            curve_resolution.paths.curve_identities,
                            scoped_resolution,
                            scope.history_state_id(),
                            effective_previous_history_state_id,
                        )?;
                        if named.is_none() {
                            break 'feature_edit;
                        }
                    }
                    let (profiles, assumed) =
                        match spatial_regions::certified_profiles(&frame, named) {
                            Some(spatial_regions::SpatialFrameProfiles::Certified(profiles)) => {
                                (profiles, false)
                            }
                            Some(spatial_regions::SpatialFrameProfiles::Assumed(profiles)) => {
                                (profiles, true)
                            }
                            None => break 'feature_edit,
                        };
                    let placement = match &spatial_group {
                        Some(group) => Some(group.placement),
                        None => operand.and_then(|operand| {
                            DesignSketchPlacement::sole_of_sketch(
                                curve_resolution.paths.placements,
                                stream,
                                &operand.entity_id,
                            )
                        }),
                    };
                    turned_profile =
                        !parallel_to_sketch_plane(spatial_sketch, &profiles, placement);
                    if turned_profile {
                        break 'feature_edit;
                    }
                    curves_state_profiles = profiles.len() == 1
                        || cap_regions::spatial::profiles_lie_apart(
                            spatial_sketch,
                            scoped_resolution.spatial_entities,
                            &profiles,
                            scoped_resolution.linear_tolerance,
                        );
                    if spatial_group.is_some() && !curves_state_profiles {
                        break 'feature_edit;
                    }
                    let selected = if profiles.len() == 1 {
                        "a profile"
                    } else {
                        "several profiles"
                    };
                    if let Ok(resolved) =
                        ProfileRef::spatial_sketch_profiles(spatial_sketch.id.clone(), profiles)
                    {
                        *profile = resolved;
                        if assumed && curves_state_profiles {
                            *inferred = true;
                            losses.push(crate::loss::F3dLossCode::FeatureSpatialProfileTransitionAssumed.note(format!(
                                "Feature {feature_id} selects {selected} of a spatial Sketch that its stored selection names, or the one profile of the Sketch; its stored transition does not certify the profile (DR-780)."
                            )).with_entity(feature_id.as_str()));
                        }
                    }
                    break 'feature_edit;
                }
                let (sketch_id_owned, native_group_id) = match profile {
                    ProfileRef::Planar(PlanarProfileRef::Sketch(sketch_id)) => {
                        (sketch_id.clone(), None)
                    }
                    ProfileRef::Planar(PlanarProfileRef::Native(native)) => {
                        let Some((operand, stream)) =
                            scope.extrude_profile().zip(native_stream(&scope.id))
                        else {
                            break 'feature_edit;
                        };
                        let Some(placement) = DesignSketchPlacement::sole_of_sketch(
                            curve_resolution.paths.placements,
                            stream,
                            &operand.entity_id,
                        ) else {
                            break 'feature_edit;
                        };
                        (
                            crate::record_ids::neutral_sketch_id(placement),
                            Some(native.clone()),
                        )
                    }
                    _ => break 'feature_edit,
                };
                let sketch_id = &sketch_id_owned;
                let Some(sketch) = sketch_by_id(sketches, fast, sketch_id.as_str()) else {
                    if native_group_id.is_some() {
                        break 'feature_edit;
                    }
                    if unresolved_profile_group {
                        *profile = ProfileRef::Planar(PlanarProfileRef::Native(scope.id.clone()));
                        break 'feature_edit;
                    }
                    if matching_groups.is_empty() {
                        break 'feature_edit;
                    }
                    let id = match matching_groups.as_slice() {
                        [group] => &group.id,
                        _ => &scope.id,
                    };
                    *profile = ProfileRef::Planar(PlanarProfileRef::Native(id.to_owned()));
                    break 'feature_edit;
                };
                planar_source = Some(sketch);
                if !picks_text {
                    if let Some((selected, note)) = text_picks::text_glyph_selection(
                        feature_id.as_str(),
                        sketch,
                        &matching_groups,
                        members,
                        scoped_resolution,
                    )? {
                        *profile = ProfileRef::Planar(selected);
                        *inferred = true;
                        losses.push(note);
                        break 'feature_edit;
                    }
                }
                if let (Some(state_id), Some(prev_state_id)) = (
                    scope.history_state_id(),
                    effective_previous_history_state_id,
                ) {
                    if is_to_termination {
                        to_distance_info = historical_extrude_to_distance(
                            sketch,
                            0.0,
                            scoped_histories,
                            state_id,
                            prev_state_id,
                            resolution.angular_tolerance,
                        );
                    }
                }
                if picks_text {
                    break 'feature_edit;
                }
                if unresolved_profile_group {
                    let sketch_key = sketch_id.clone();
                    if let Some(merged) = compose_same_sketch_profile_group(
                        scope,
                        sketch,
                        &sketch_key,
                        curve_resolution.paths.curve_identities,
                        curve_resolution.paths.sketch_entities,
                        scoped_resolution,
                    )? {
                        *profile = merged;
                        scoped_resolution
                            .profile_work
                            .record(ProfileNotes::COMPOSED_GROUPS);
                        break 'feature_edit;
                    } else if native_group_id.is_none()
                        && (scope.extrude_native_profiles().is_some()
                            || scope.extrude_profile().is_none())
                    {
                        *profile = ProfileRef::Planar(PlanarProfileRef::Native(scope.id.clone()));
                        break 'feature_edit;
                    }
                }
                if let Some(selected) = compact_profile_arrangement(
                    scope,
                    sketch,
                    curve_resolution,
                    curves(),
                    scoped_resolution,
                )? {
                    *profile = selected;
                    break 'feature_edit;
                }
                let explicit_profiles = scope
                    .extrude_profile()
                    .zip(native_stream(&scope.id))
                    .and_then(|(profile_operand, stream)| {
                        resolved_sketch_profile_regions_indexed(
                            stream,
                            profile_operand,
                            sketch,
                            (
                                curve_resolution.paths.curve_identities,
                                curve_resolution.paths.sketch_entities,
                            ),
                            scoped_resolution.linear_tolerance,
                            false,
                            fast,
                        )
                        .or_else(|| {
                            ellipse_rings::whole_curve_regions(
                                stream,
                                profile_operand,
                                sketch,
                                curve_resolution.paths.curve_identities,
                                curve_resolution.paths.sketch_entities,
                                scoped_resolution.linear_tolerance,
                            )
                        })
                    });
                let mut unresolved_region_operand = None;
                if explicit_profiles.is_none() {
                    if let Some((operand, stream)) = scope
                        .extrude_profile()
                        .zip(native_stream(&scope.id))
                        .filter(|(operand, _)| operand.planar_region_selection().is_some())
                    {
                        if let Some(states) = scope
                            .history_state_id()
                            .zip(effective_previous_history_state_id)
                        {
                            if let Some((selected, codes)) = region_members::resolve_stale(
                                stream,
                                operand,
                                sketch,
                                curve_resolution.paths.curve_identities,
                                scoped_resolution,
                                states,
                                travel,
                            )? {
                                *profile = ProfileRef::Planar(selected);
                                *inferred = true;
                                losses.extend(codes.into_iter().map(|code| {
                                    code.note(format!("Feature {feature_id} uses the regions certified by its stored transition, because its region selection contains stale curve identities.")).with_entity(feature_id.as_str())
                                }));
                                break 'feature_edit;
                            }
                        }
                        if let Some(selected) = region_members::resolve(
                            stream,
                            operand,
                            sketch,
                            curve_resolution.paths.curve_identities,
                            curve_resolution.paths.sketch_entities,
                            scoped_resolution,
                            region_members::Reading::ASSUMED,
                        )? {
                            *profile = ProfileRef::Planar(selected);
                            break 'feature_edit;
                        }
                        if let Some(states) = scope
                            .history_state_id()
                            .zip(effective_previous_history_state_id)
                        {
                            if let Some((selected, codes)) = region_members::resolve_certified(
                                stream,
                                operand,
                                sketch,
                                curve_resolution.paths.curve_identities,
                                scoped_resolution,
                                states,
                                travel,
                            )? {
                                *profile = ProfileRef::Planar(selected);
                                *inferred |= !codes.is_empty();
                                losses.extend(codes.into_iter().map(|code| {
                                    code.note(format!("{feature_id}: stored profile entries use their participating intervals on the certified cap boundary")).with_entity(feature_id.as_str())
                                }));
                                break 'feature_edit;
                            }
                        }
                        if let Some(states) = scope
                            .history_state_id()
                            .zip(effective_previous_history_state_id)
                        {
                            let named = named_region_curves(
                                stream,
                                operand,
                                sketch,
                                &curve_resolution.paths,
                                fast,
                            );
                            if let Some(selected) = cap_regions::compact::intersect_candidate(
                                sketch,
                                scoped_resolution,
                                states,
                                travel,
                                &named,
                            )? {
                                *profile = ProfileRef::Planar(selected);
                                break 'feature_edit;
                            }
                        }
                        if let Some(selected) = region_members::resolve_named(
                            stream,
                            operand,
                            sketch,
                            curve_resolution.paths.curve_identities,
                            curve_resolution.paths.sketch_entities,
                            scoped_resolution,
                            true,
                        )? {
                            *profile = ProfileRef::Planar(selected);
                            losses.push(crate::loss::F3dLossCode::FeatureProfileUnnamedSplitIgnored.note(
                                format!("Feature {feature_id} omits unnamed tail-marker-1 curves that split its profile face.")
                            ));
                            break 'feature_edit;
                        }
                        if let Some(regions) = resolved_sketch_profile_regions_indexed(
                            stream,
                            operand,
                            sketch,
                            (
                                curve_resolution.paths.curve_identities,
                                curve_resolution.paths.sketch_entities,
                            ),
                            scoped_resolution.linear_tolerance,
                            true,
                            fast,
                        ) {
                            if let Ok(selected) =
                                PlanarProfileRef::sketch_regions(sketch_id.clone(), regions)
                            {
                                *profile = ProfileRef::Planar(selected);
                                break 'feature_edit;
                            }
                        }
                        unresolved_region_operand = Some(operand);
                    }
                }
                let assumed_kind = unresolved_region_operand
                    .is_some_and(DesignSketchProfileOperand::has_assumed_member_kind);
                let cap_loss = || {
                    crate::loss::F3dLossCode::FeatureProfileTransitionRegionAssumed.note(format!(
                        "Feature {feature_id} takes its profile from the regions that the caps of its stored transition show; its stored rings have members of kind 0 and state no region."
                    )).with_entity(feature_id.as_str())
                };
                if unresolved_region_operand.is_some() {
                    if let Some(current) = absent_curves::current_profile(
                        feature_id,
                        scope,
                        absent_curves,
                        curve_resolution,
                        scoped_resolution,
                        curves(),
                    )? {
                        *profile = ProfileRef::Planar(current.selected);
                        *inferred |= current.assumed.is_some();
                        absent_curves_read = true;
                        losses.extend(current.assumed);
                        break 'feature_edit;
                    }
                }
                if !matching_groups.is_empty() {
                    let inferred_before = scoped_resolution.profile_work.inferred_counts();
                    let assumed_before = scoped_resolution.profile_work.assumed();
                    let local_store;
                    let state_indexes = match fast {
                        Some(fast) => fast.face_points.store,
                        None => {
                            local_store = StateIndexStore::default();
                            &local_store
                        }
                    };
                    let mut selections = Vec::new();
                    for group in &matching_groups {
                        let selection = resolved_extrude_profile_selection(
                            sketch_id,
                            group,
                            members,
                            sketch,
                            scoped_resolution,
                            ExtrudeTransition {
                                history_state_id: scope.history_state_id(),
                                previous_history_state_id: effective_previous_history_state_id,
                                cut,
                                reach: travel.reach(),
                            },
                            state_indexes,
                        )?;
                        selections.push(selection);
                    }
                    if let Some(merged) = merge_resolved_profile_selections(sketch_id, &selections)
                    {
                        let use_merged =
                            match (&explicit_profiles, unresolved_region_operand, &merged) {
                                (None, None, _) => true,
                                (None, Some(operand), ProfileRef::Planar(_)) => {
                                    assumed_kind
                                        || operand.region_selection.as_ref().is_some_and(
                                            |selection| {
                                                selection.is_beyond_one_face_rings()
                                                    || selection.has_secondary_identity()
                                            },
                                        )
                                }
                                (Some(explicit), _, merged) => {
                                    selects_explicit_regions(merged, sketch_id, explicit)
                                }
                                _ => false,
                            };
                        let checked = match &merged {
                            ProfileRef::Planar(shown) if explicit_profiles.is_none() => {
                                if use_merged {
                                    transition_check::of_extrude(
                                        shown,
                                        unresolved_region_operand,
                                        scope,
                                        sketch,
                                        (curve_resolution, ShownBy::Faces),
                                        scoped_resolution,
                                    )?
                                } else {
                                    Checked::Refused
                                }
                            }
                            _ if use_merged => Checked::Agrees,
                            _ => Checked::Refused,
                        };
                        let lost = absent_curves.map_or_else(String::new, |absent| {
                            format!(
                                " Its Sketch does not hold the stored curves {:?}.",
                                absent.identities
                            )
                        });
                        let shown = match checked {
                            Checked::Agrees => Some(merged),
                            Checked::Assumed(assumed) => {
                                *inferred = true;
                                shown_beside_open_rings = true;
                                transition_loss = Some(crate::loss::F3dLossCode::FeatureProfileTransitionRegionAssumed.note(format!(
                                    "Feature {feature_id} takes its profile from the regions that its stored transition shows, without a region that fills a stored hole, and from its stored rings that close; no stored ring contradicts this profile, and not every stored ring closes with its stored pieces.{lost}"
                                )).with_entity(feature_id.as_str()));
                                Some(ProfileRef::Planar(assumed))
                            }
                            Checked::Unread => {
                                *inferred = true;
                                transition_loss = Some(crate::loss::F3dLossCode::FeatureProfileTransitionRegionAssumed.note(format!(
                                    "Feature {feature_id} takes its profile from the regions that its stored transition shows; the reading of its stored rings reached a work cap, so they are not compared.{lost}"
                                )).with_entity(feature_id.as_str()));
                                Some(merged)
                            }
                            Checked::Stored(stored) => {
                                scoped_resolution
                                    .profile_work
                                    .set_inferred_counts(inferred_before);
                                scoped_resolution.profile_work.set_assumed(assumed_before);
                                *profile = ProfileRef::Planar(stored);
                                break 'feature_edit;
                            }
                            Checked::Refused | Checked::Edited(..) => {
                                transition_refused = use_merged;
                                if let (true, ProfileRef::Planar(shown)) = (use_merged, merged) {
                                    refused_regions = Some(shown);
                                }
                                None
                            }
                        };
                        if let Some(shown) = shown {
                            let after = scoped_resolution.profile_work.inferred_counts();
                            let holes = inferred_before
                                .0
                                .checked_add(usize::from(after.0 > inferred_before.0))
                                .ok_or_else(|| {
                                    CodecError::malformed("inferred hole count overflows usize")
                                })?;
                            let regions = inferred_before
                                .1
                                .checked_add(usize::from(after.1 > inferred_before.1))
                                .ok_or_else(|| {
                                    CodecError::malformed("inferred region count overflows usize")
                                })?;
                            scoped_resolution
                                .profile_work
                                .set_inferred_counts((holes, regions));
                            *profile = shown;
                            break 'feature_edit;
                        }
                    }
                    scoped_resolution
                        .profile_work
                        .set_inferred_counts(inferred_before);
                    scoped_resolution.profile_work.set_assumed(assumed_before);
                }
                if let Some(profiles) = explicit_profiles {
                    let sketch_id = sketch_id.clone();
                    *profile = ProfileRef::Planar(
                        match PlanarProfileRef::sketch_regions(sketch_id, profiles) {
                            Ok(profile) => profile,
                            Err(_) => PlanarProfileRef::Native(scope.id.clone()),
                        },
                    );
                    break 'feature_edit;
                }
                if unresolved_region_operand.is_some() {
                    if let Some(native) = &native_group_id {
                        *profile = ProfileRef::Planar(PlanarProfileRef::Native(native.clone()));
                    } else {
                        *profile = ProfileRef::Planar(
                            PlanarProfileRef::sketch_selection(
                                sketch_id.clone(),
                                vec![scope.id.clone()],
                            )
                            .unwrap_or_else(|_| PlanarProfileRef::Native(scope.id.clone())),
                        );
                    }
                    if !assumed_kind {
                        break 'feature_edit;
                    }
                    if let Some(own) = own_ring_profile(
                        scope,
                        false,
                        curve_resolution,
                        &resolution,
                        own_rings::Coincident::Assumed,
                        curves(),
                    )? {
                        *profile = ProfileRef::Planar(own);
                        break 'feature_edit;
                    }
                }
                if native_group_id.is_some() {
                    break 'feature_edit;
                }
                let sketch_id = sketch_id.clone();
                if matching_groups.is_empty()
                    && curve_resolution
                        .paths
                        .profile_curves
                        .iter()
                        .any(|selection| {
                            native_stream(&selection.id) == native_stream(&scope.id)
                                && selection.scope_record_index == scope.record_index
                                && selection.compact_references()
                        })
                {
                    *profile = ProfileRef::Planar(
                        PlanarProfileRef::sketch_selection(
                            sketch.id.clone(),
                            vec![scope.id.clone()],
                        )
                        .unwrap_or_else(|_| PlanarProfileRef::Native(scope.id.clone())),
                    );
                    if let Some(states) = scope
                        .history_state_id()
                        .zip(effective_previous_history_state_id)
                    {
                        if let Some(selected) =
                            compact_profile_loops_indexed(scope, sketch, curve_resolution, curves())
                        {
                            if cap_regions::compact::selection_agrees(
                                sketch,
                                scoped_resolution,
                                &selected,
                                states,
                                travel,
                            )? {
                                *profile = selected;
                                break 'feature_edit;
                            }
                        }
                    }
                }
                if let Some(states) = scope
                    .history_state_id()
                    .zip(effective_previous_history_state_id)
                {
                    if let Some(group) = scope.extrude_profile().and_then(|operand| {
                        sole_profile_group(scope, operand, curve_resolution.groups)
                    }) {
                        if let Some(selected) = compact_members::resolve(
                            group,
                            &curve_resolution.paths,
                            scoped_resolution,
                            states,
                            travel,
                        )? {
                            *profile = ProfileRef::Planar(selected);
                            if assumed_kind {
                                *inferred = true;
                                transition_loss = Some(cap_loss());
                            }
                            break 'feature_edit;
                        }
                    }
                }
                if matching_groups.is_empty() {
                    if assumed_kind
                        || scope
                            .extrude_profile()
                            .is_none_or(|operand| operand.region_selection.is_none())
                    {
                        if let Some(states) = scope
                            .history_state_id()
                            .zip(effective_previous_history_state_id)
                        {
                            if let Some(candidate) = cap_regions::compact::added_candidate(
                                sketch,
                                scoped_resolution,
                                states,
                                travel,
                            )? {
                                if assumed_kind {
                                    *inferred = true;
                                    transition_loss = Some(cap_loss());
                                }
                                if assumed_kind || !selects_whole_sketch(&candidate, sketch) {
                                    *profile = ProfileRef::Planar(candidate);
                                }
                            }
                        }
                    }
                    break 'feature_edit;
                }
                let group_ids: Vec<_> = matching_groups
                    .iter()
                    .map(|group| group.id.clone())
                    .collect();
                let fallback = match PlanarProfileRef::sketch_selection(sketch_id, group_ids) {
                    Ok(profile) => profile,
                    Err(_) => PlanarProfileRef::Native(scope.id.clone()),
                };
                *profile = ProfileRef::Planar(fallback);
            }
            Ok(())
        })();
        edit_result?;
        let final_sketch = match &*profile {
            ProfileRef::Planar(
                PlanarProfileRef::Sketch(sketch)
                | PlanarProfileRef::SketchProfiles { sketch, .. }
                | PlanarProfileRef::SketchRegions { sketch, .. }
                | PlanarProfileRef::SketchEntities { sketch, .. }
                | PlanarProfileRef::SketchSelection { sketch, .. },
            ) => Some(sketch),
            _ => None,
        };
        planar_source = planar_source
            .or_else(|| final_sketch.and_then(|id| sketch_by_id(sketches, fast, id.as_str())));
        if planar_source.is_none() {
            if let Some((operand, stream)) = scope.extrude_profile().zip(native_stream(&scope.id)) {
                if let Some(placement) = DesignSketchPlacement::sole_of_sketch(
                    curve_resolution.paths.placements,
                    stream,
                    &operand.entity_id,
                ) {
                    let id = crate::record_ids::neutral_sketch_id(placement);
                    planar_source = sketch_by_id(sketches, fast, id.as_str());
                }
            }
        }

        let unstated = |profile: &ProfileRef| match (profile, planar_source) {
            (ProfileRef::Planar(PlanarProfileRef::SketchRegions { regions, .. }), Some(sketch)) => {
                regions.iter().any(|region| match region {
                    crate::design::profiles::SketchProfileRegion::Trimmed {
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
                        .is_none(),
                    crate::design::profiles::SketchProfileRegion::Loops { .. } => false,
                })
            }
            _ => false,
        };
        // Regions whose boundaries run along parts of pieces state no profile, so
        // the readings below are tried in their place.
        let mut unread_regions = None;
        if let Some(sketch) = planar_source.filter(|_| unstated(profile)) {
            let native =
                PlanarProfileRef::sketch_selection(sketch.id.clone(), vec![scope.id.clone()])
                    .unwrap_or_else(|_| PlanarProfileRef::Native(scope.id.clone()));
            unread_regions = Some((
                std::mem::replace(profile, ProfileRef::Planar(native)),
                *inferred,
            ));
            *inferred = was_inferred;
            transition_loss = None;
            absent_curves_read = false;
            resolution
                .profile_work
                .set_inferred_counts(inferred_before_feature);
            resolution.profile_work.set_assumed(assumed_before_feature);
            let lost_member = crate::loss::F3dLossCode::FeatureProfileMemberReferenceLost.kind();
            let charged = losses.split_off(charged_from);
            losses.extend(charged.into_iter().filter(|loss| loss.code == lost_member));
        }

        if matches!(
            &*profile,
            ProfileRef::Planar(
                PlanarProfileRef::Native(_) | PlanarProfileRef::SketchSelection { .. }
            )
        ) {
            if let Some(selected) = own_ring_profile(
                scope,
                false,
                curve_resolution,
                &resolution,
                own_rings::Coincident::Assumed,
                curves(),
            )? {
                *profile = ProfileRef::Planar(selected);
            }
        }
        let needs_cap = (unread_regions.is_some() || !transition_refused)
            && matches!(
                &*profile,
                ProfileRef::Planar(
                    PlanarProfileRef::Native(_) | PlanarProfileRef::SketchSelection { .. }
                )
            );
        let stays_native = |profile: &ProfileRef| {
            !picks_text
                && matches!(
                    profile,
                    ProfileRef::Planar(
                        PlanarProfileRef::Native(_) | PlanarProfileRef::SketchSelection { .. }
                    )
                )
        };
        let material = |undecided| {
            let (shown, assumptions) = resolution.profile_work.reading(|| {
                changed_material_profile(
                    scope,
                    planar_source.or_else(|| {
                        absent_curves::stored_sketch(scope, curve_resolution, curves())
                    }),
                    (travel, undecided),
                    curve_resolution,
                    &resolution,
                    curves(),
                )
            });
            Ok::<_, CodecError>(shown?.map(|shown| (shown, assumptions)))
        };
        if shown_beside_open_rings
            && transition_loss.is_some()
            && changed_material_shows_whole(
                profile,
                scope,
                planar_source,
                travel,
                curve_resolution,
                &resolution,
                curves(),
            )?
        {
            transition_loss = None;
        }
        // The faces that a Cut leaves beside the picked area can name the same
        // curves, so a cap of the state after it does not outrank the material.
        // Material that decides with the names of the rings bars no cap.
        let cut_away = if cut && stays_native(profile) {
            material(Undecided::Refused)?
        } else {
            None
        };
        if needs_cap && !picks_text {
            if let (Some(sketch), Some(state), Some(offsets)) = (
                planar_source,
                scope.history_state_id(),
                cap_regions::after_state_cap_offsets(travel),
            ) {
                let histories = histories_of_scope(
                    resolution.scope_histories.of(&scope.id),
                    resolution.histories,
                );
                let required = scope
                    .extrude_profile()
                    .and_then(|operand| {
                        Some(named_region_curves(
                            native_stream(&scope.id)?,
                            operand,
                            sketch,
                            &curve_resolution.paths,
                            fast,
                        ))
                    })
                    .unwrap_or_default();
                let (proven, assumptions) = resolution.profile_work.reading(|| {
                    cap_regions::after_state_selection_with_fallback(
                        sketch,
                        resolution.scoped(histories),
                        state,
                        &offsets,
                        Some(travel.operation),
                        &required,
                        true,
                    )
                });
                if let Some(ResolvedProfileSelection::Regions(regions)) = proven? {
                    if let Some(selected) =
                        PlanarProfileRef::sketch_regions(sketch.id.clone(), regions)
                            .ok()
                            .filter(|selected| {
                                cut_away.as_ref().is_none_or(|(changed, _)| {
                                    changed.shown.uses_names() || changed.shown.profile == *selected
                                })
                            })
                    {
                        let selected = ProfileRef::Planar(selected);
                        if unstated(&selected) {
                            unread_regions = Some((selected, true));
                        } else {
                            resolution
                                .profile_work
                                .set_inferred_counts(inferred_before_feature);
                            resolution.profile_work.set_assumed(assumed_before_feature);
                            resolution.profile_work.assume(assumptions);
                            *profile = selected;
                            *inferred = true;
                            transition_loss = None;
                            losses.push(crate::loss::F3dLossCode::FeatureProfileArrangementRegionAssumed.note(
                                format!("Feature {feature_id} interprets its unresolved profile as bounded faces of the non-construction curve arrangement.")
                            ).with_entity(feature_id.as_str()));
                            losses.push(crate::loss::F3dLossCode::FeatureProfileAfterStateCapAssumed.note(
                                format!("Feature {feature_id} selects the unique arrangement region set whose boundary equals its after-state travel cap.")
                            ).with_entity(feature_id.as_str()));
                        }
                    }
                }
            }
        }

        if matches!(
            &*profile,
            ProfileRef::Planar(
                PlanarProfileRef::Native(_) | PlanarProfileRef::SketchSelection { .. }
            )
        ) {
            if let Some(selected) = own_ring_profile(
                scope,
                true,
                curve_resolution,
                &resolution,
                own_rings::Coincident::Assumed,
                curves(),
            )? {
                *profile = ProfileRef::Planar(selected);
                *inferred = true;
                losses.push(crate::loss::F3dLossCode::FeatureProfilePartsOutlineAssumed.note(
                    format!("Feature {feature_id} takes its profile from the stored outline of its picked parts; the stored rings of a part state no area in the Sketch, and each curve that the outline does not name lies between parts or along a cut into one (DR-4294).")
                ).with_entity(feature_id.as_str()));
            }
        }

        let contradiction = if transition_refused {
            " The regions of its stored transition contradict its stored rings or cannot be compared with them."
        } else {
            ""
        };
        for coincident in own_rings::Coincident::OF_EDITED_SKETCH {
            if !matches!(
                &*profile,
                ProfileRef::Planar(
                    PlanarProfileRef::Native(_) | PlanarProfileRef::SketchSelection { .. }
                )
            ) {
                break;
            }
            if let Some(selected) = own_ring_profile(
                scope,
                false,
                curve_resolution,
                &resolution,
                coincident,
                curves(),
            )? {
                *profile = ProfileRef::Planar(selected);
                *inferred = true;
                losses.extend(own_ring_losses(feature_id, coincident, contradiction));
            }
        }
        if stays_native(profile) {
            let shown = if cut {
                cut_away
            } else {
                material(Undecided::Refused)?
            };
            let shown =
                shown.filter(|(changed, _)| states_profile(changed, profile_places.is_some()));
            if let Some((changed, assumptions)) = shown.filter(|(changed, _)| {
                !unstated(&ProfileRef::Planar(changed.shown.profile.clone()))
            }) {
                resolution.profile_work.assume(assumptions);
                losses.push(changed_material_loss(
                    feature_id,
                    &changed,
                    Undecided::Refused,
                ));
                *profile = ProfileRef::Planar(changed.shown.profile);
                *inferred = true;
            }
        }

        losses.extend(transition_loss);

        if !picks_text
            && matches!(
                &*profile,
                ProfileRef::Planar(
                    PlanarProfileRef::Native(_) | PlanarProfileRef::SketchSelection { .. }
                )
            )
        {
            if let Some(selected) = placed_profile(
                scope,
                profile_places.as_ref(),
                planar_source,
                travel,
                curve_resolution,
                &resolution,
            ) {
                *profile = ProfileRef::Planar(selected);
                *inferred = true;
                losses.push(crate::loss::F3dLossCode::FeatureProfileAfterStateCapAssumed.note(
                    format!("Feature {feature_id} takes its profile from the start section of its new body: with the stored placement of the component that holds its Sketch, curves of the Sketch run along each edge of that section.{contradiction}")
                ).with_entity(feature_id.as_str()));
            }
        }

        if !picks_text
            && !transition_refused
            && profile_places.is_none()
            && matches!(
                &*profile,
                ProfileRef::Planar(
                    PlanarProfileRef::Native(_) | PlanarProfileRef::SketchSelection { .. }
                )
            )
        {
            if let Some(selected) =
                section_profile(scope, planar_source, travel, curve_resolution, &resolution)?
            {
                *profile = ProfileRef::Planar(selected);
                *inferred = true;
                losses.push(crate::loss::F3dLossCode::FeatureProfileArrangementRegionAssumed.note(
                    format!("Feature {feature_id} interprets its unresolved profile as bounded faces of the non-construction curve arrangement.")
                ).with_entity(feature_id.as_str()));
                losses.push(crate::loss::F3dLossCode::FeatureProfileAfterStateCapAssumed.note(
                    format!("Feature {feature_id} selects the arrangement regions whose boundary equals both end sections of its new body and holds each curve that its outer rings name and its Sketch holds.")
                ).with_entity(feature_id.as_str()));
            }
        }

        if stays_native(profile) {
            let histories = histories_of_scope(
                resolution.scope_histories.of(&scope.id),
                resolution.histories,
            );
            let (stale, assumptions) = resolution.profile_work.reading(|| {
                absent_curves::from_rings(
                    scope,
                    curve_resolution,
                    resolution.scoped(histories),
                    curves(),
                )
            });
            let mut stale = stale?;
            if let (Some(absent_curves::StaleProfile { selected: area, .. }), true) =
                (&stale, transition_refused)
            {
                let shown = match (&refused_regions, planar_source) {
                    (Some(shown), Some(sketch)) => transition_check::shows_part_of(
                        shown,
                        area,
                        sketch,
                        resolution.scoped(histories),
                    )?,
                    _ => false,
                };
                stale = stale.filter(|_| shown);
            }
            if let Some(absent_curves::StaleProfile { selected, reading }) =
                stale.filter(|stale| !unstated(&ProfileRef::Planar(stale.selected.clone())))
            {
                resolution.profile_work.assume(assumptions);
                *profile = ProfileRef::Planar(selected);
                *inferred = true;
                losses.push(crate::loss::F3dLossCode::FeatureProfileRegionIdentitiesStale.note(
                    format!("Feature {feature_id} takes its profile from its stored rings {reading}.{contradiction}")
                ));
            }
        }

        if stays_native(profile) {
            let histories = histories_of_scope(
                resolution.scope_histories.of(&scope.id),
                resolution.histories,
            );
            let (current, assumptions) = resolution.profile_work.reading(|| {
                absent_curves::construction_curves::profile(
                    scope,
                    profile_places.as_ref(),
                    travel,
                    curve_resolution,
                    resolution.scoped(histories),
                    curves(),
                )
            });
            let current = current?.map(ProfileRef::Planar);
            if let Some(selected) = current.filter(|selected| !unstated(selected)) {
                resolution.profile_work.assume(assumptions);
                *profile = selected;
                *inferred = true;
                losses.push(crate::loss::F3dLossCode::FeatureProfileRegionIdentitiesStale.note(
                    format!("Feature {feature_id} takes its profile from the regions of its Sketch within its stored rings, which close with curves that are construction geometry now; its stored step changes material over these regions alone (DR-4294).{contradiction}")
                ));
            }
        }

        if stays_native(profile) && !transition_refused && profile_places.is_none() {
            let (selected, assumptions) = resolution.profile_work.reading(|| {
                stored_loop_profile(scope, planar_source, travel, curve_resolution, &resolution)
            });
            let selected = selected?.map(ProfileRef::Planar);
            if let Some(selected) = selected.filter(|selected| !unstated(selected)) {
                resolution.profile_work.assume(assumptions);
                *profile = selected;
                *inferred = true;
                losses.push(crate::loss::F3dLossCode::FeatureProfileArrangementRegionAssumed.note(
                    format!("Feature {feature_id} interprets its unresolved profile as bounded faces of the non-construction curve arrangement.")
                ));
                losses.push(crate::loss::F3dLossCode::FeatureProfileAfterStateCapAssumed.note(
                    format!("Feature {feature_id} selects the arrangement regions whose boundaries equal the caps of one plane of its travel.")
                ));
                losses.push(crate::loss::F3dLossCode::FeatureProfileRegionIdentitiesStale.note(
                    format!("Feature {feature_id} takes the regions under its stored caps, because the loops of its region selection no longer bound a region of its Sketch.")
                ));
            }
        }

        if stays_native(profile) {
            let shown = material(Undecided::Assumed)?
                .filter(|(changed, _)| states_profile(changed, profile_places.is_some()));
            if let Some((changed, assumptions)) = shown.filter(|(changed, _)| {
                !unstated(&ProfileRef::Planar(changed.shown.profile.clone()))
            }) {
                resolution.profile_work.assume(assumptions);
                losses.push(changed_material_loss(
                    feature_id,
                    &changed,
                    Undecided::Assumed,
                ));
                *profile = ProfileRef::Planar(changed.shown.profile);
                *inferred = true;
            }
        }
        let lost_curves = absent_curves.filter(|absent| {
            stays_native(profile) && profile_places.is_none() && !absent.identities.is_empty()
        });
        if let Some(absent) = lost_curves {
            let sketch = planar_source
                .or_else(|| absent_curves::stored_sketch(scope, curve_resolution, curves()));
            let (shown, assumptions) = resolution.profile_work.reading(|| match sketch {
                Some(sketch) => {
                    lone_changed_regions(scope, sketch, travel, curve_resolution, &resolution)
                }
                None => Ok(None),
            });
            let shown =
                shown?.filter(|shown| !unstated(&ProfileRef::Planar(shown.profile.clone())));
            if let Some(shown) = shown {
                resolution.profile_work.assume(assumptions);
                losses.push(lone_regions_loss(feature_id, shown.idle, absent));
                *profile = ProfileRef::Planar(shown.profile);
                *inferred = true;
            }
        }

        if let ProfileRef::Planar(whole) = &*profile {
            let histories = histories_of_scope(
                resolution.scope_histories.of(&scope.id),
                resolution.histories,
            );
            let (selected, assumptions) = resolution.profile_work.reading(|| match planar_source {
                Some(sketch) => {
                    crossing_loops::trimmed(whole, sketch, resolution.scoped(histories))
                }
                None => Ok(None),
            });
            let selected = selected?.map(ProfileRef::Planar);
            if let Some(selected) = selected.filter(|selected| !unstated(selected)) {
                resolution.profile_work.assume(assumptions);
                *profile = selected;
                *inferred = true;
                losses.push(crate::loss::F3dLossCode::FeatureProfileChangedCurveAssumed.note(
                    format!("Feature {feature_id} selects a whole Sketch loop whose curves run past their crossings; the profile is the only area that every curve of the loop bounds, and the parts of the curves beyond the crossings are assumed to bound nothing (DR-4294).")
                ).with_entity(feature_id.as_str()));
            }
        }
        if !unstated(profile) && !picks_text && profile_places.is_none() {
            let (kept, assumptions) = resolution.profile_work.reading(|| {
                profile_without_left_regions(profile, scope, planar_source, travel, &resolution)
            });
            if let Some(kept) = kept? {
                resolution.profile_work.assume(assumptions);
                *profile = ProfileRef::Planar(kept);
                *inferred = true;
                losses.push(crate::loss::F3dLossCode::FeatureProfileTransitionRegionAssumed.note(
                    format!("Feature {feature_id} leaves out the regions of its stored area over which its stored step changes nothing although it reaches them; curves that its stored rings do not name divide this area, and they are assumed to be later than the step (DR-4294).")
                ).with_entity(feature_id.as_str()));
            }
        }
        if let Some(whole) = divide_loop_regions(
            profile,
            sketches,
            &resolution,
            fast,
            feature_id.as_str(),
            losses,
        ) {
            let own = own_ring_profile(
                scope,
                false,
                curve_resolution,
                &resolution,
                own_rings::Coincident::Refused,
                curves(),
            )?;
            if own.is_none_or(|own| !own_rings::states_loops(&own, &whole, sketches)) {
                losses.push(
                    crate::loss::F3dLossCode::FeatureProfileRegionDivisionAssumed.note(format!(
                        "Feature {feature_id} selects the atomic regions of a whole-loop region that holds sketch loops its hole list does not name; its stored rings do not state the whole loops with their pieces (DR-4294)."
                    )).with_entity(feature_id.as_str()),
                );
            }
        }
        if let Some(absent) = absent_curves.filter(|_| {
            !absent_curves_read
                && matches!(
                    &*profile,
                    ProfileRef::Planar(
                        PlanarProfileRef::Sketch(_)
                            | PlanarProfileRef::SketchRegions { .. }
                            | PlanarProfileRef::SketchProfiles { .. }
                    )
                )
                && !losses[charged_from..].iter().any(|loss| {
                    [
                        crate::loss::F3dLossCode::FeatureProfileRegionIdentitiesStale,
                        crate::loss::F3dLossCode::FeatureProfileTransitionRegionAssumed,
                        crate::loss::F3dLossCode::FeatureProfileMemberReferenceLost,
                    ]
                    .iter()
                    .any(|code| loss.code == code.kind())
                })
        }) {
            *inferred = true;
            losses.push(
                crate::loss::F3dLossCode::FeatureProfileRegionIdentitiesStale.note(format!(
                    "Feature {feature_id} reads its profile without the curves {:?} of its stored selection, which its Sketch does not hold.",
                    absent.identities
                )),
            );
        }
        let undivided = match &*profile {
            ProfileRef::SpatialSketchProfiles { sketch, profiles }
                if profiles.len() > 1 && !curves_state_profiles =>
            {
                Some(sketch.clone())
            }
            _ => None,
        };
        let unread_regions = unread_regions.filter(|_| {
            matches!(
                &*profile,
                ProfileRef::Planar(
                    PlanarProfileRef::Native(_) | PlanarProfileRef::SketchSelection { .. }
                )
            )
        });
        let has_unstated = unread_regions.is_some();
        if let Some((regions, regions_inferred)) = unread_regions {
            *profile = regions;
            *inferred = regions_inferred;
        }
        let reason = native_profile_reason(
            profile,
            scope,
            sketches,
            (
                curve_resolution.paths.curve_identities,
                curve_resolution.paths.sketch_entities,
            ),
        )
        .or_else(|| {
            (transition_refused
                && matches!(&*profile, ProfileRef::Planar(PlanarProfileRef::Native(_))))
            .then(|| {
                "its stored rings do not close, and the regions of its stored transition contradict them or cannot be compared with them"
                    .to_owned()
            })
        })
        .or_else(|| {
            has_unstated.then(|| {
                "a boundary of the regions read from its selection does not run whole pieces of the curves of the complete Sketch, uses a line no longer than the tolerance, or can be cut by a curve that is not read"
                    .to_owned()
            })
        })
        .map(|reason| format!("a native pick within its Sketch: {reason}"))
        .or_else(|| {
            let reason = if curves_state_profiles {
                None
            } else {
                spatial_profile_reason(profile, resolution.spatial_sketches, turned_profile)
            };
            reason.map(|reason| format!("a native pick within its spatial Sketch: {reason}"))
        })
        .or_else(|| {
            curve_group_reason(profile, scope, absent_curves, curve_resolution)
                .map(|reason| format!("a native pick: {reason}"))
        });
        if let Some(reason) = reason {
            losses.push(
                crate::loss::F3dLossCode::FeatureProfileRegionUnresolved
                    .note(format!(
                        "Feature {feature_id} keeps its profile as {reason}."
                    ))
                    .with_entity(feature_id.as_str()),
            );
        }
        if let Some(sketch) = undivided {
            if let Ok(selection) =
                ProfileRef::spatial_sketch_selection(sketch, vec![scope.id.clone()])
            {
                *profile = selection;
            }
        }
        if let Some((sk_id, prof_indices)) = historical_face_sketch_info {
            properties
                .entry(cadmpeg_core::nonblank_literal!("historical_face_sketch"))
                .or_insert(sk_id);
            properties
                .entry(cadmpeg_core::nonblank_literal!("historical_face_profiles"))
                .or_insert(prof_indices);
        }
        losses.extend(curved_face_note);
        losses.extend(untyped_local_id_note);
        if let Some(face_off) = historical_face_offset_info {
            if face_off.abs() > 1.0e-4 {
                properties
                    .entry(cadmpeg_core::nonblank_literal!("historical_face_offset"))
                    .or_insert_with(|| face_off.to_string());
            }
        }
        if to_distance_info.is_none() && is_to_termination {
            let scoped_histories = histories_of_scope(
                resolution.scope_histories.of(&scope.id),
                resolution.histories,
            );
            let previous =
                cadmpeg_f3d_native::history_records::states::effective_scope_previous_history_state_id(
                    scope,
                    scoped_histories,
                );
            let sketch = match profile {
                ProfileRef::Planar(
                    PlanarProfileRef::Sketch(id)
                    | PlanarProfileRef::SketchProfiles { sketch: id, .. }
                    | PlanarProfileRef::SketchRegions { sketch: id, .. }
                    | PlanarProfileRef::SketchSelection { sketch: id, .. },
                ) => sketch_by_id(sketches, fast, id.as_str()),
                _ => None,
            };
            if let (Some(state), Some(previous), Some(sketch)) =
                (scope.history_state_id(), previous, sketch)
            {
                to_distance_info = historical_extrude_to_distance(
                    sketch,
                    0.0,
                    scoped_histories,
                    state,
                    previous,
                    resolution.angular_tolerance,
                );
            }
        }
        if let Some(dist) = to_distance_info {
            properties
                .entry(cadmpeg_core::nonblank_literal!("extrude_to_distance"))
                .or_insert_with(|| dist.to_string());
        }
        if has_unstated
            || !matches!(
                profile,
                ProfileRef::Planar(PlanarProfileRef::SketchRegions { .. })
            )
        {
            resolution.profile_work.discard_island_assumptions();
        }
        resolution.profile_work.finish_selection();
        resolution.profile_work.name_counted(&scope.id, counts);
        *inferred |= resolution.profile_work.assumptions() != assumptions;
        losses.extend(
            resolution
                .profile_work
                .coincident_losses(coincident, &format!("Feature {feature_id}")),
        );
    }
    Ok(())
}

fn sorted(
    mut entities: Vec<&cadmpeg_ir::design::ids::SketchEntityId>,
) -> Vec<&cadmpeg_ir::design::ids::SketchEntityId> {
    entities.sort_unstable();
    entities
}

fn selects_whole_sketch(
    selection: &crate::design::profiles::PlanarProfileRef,
    sketch: &crate::design::sketches::Sketch,
) -> bool {
    use crate::design::profiles::SketchProfileRegion;

    let crate::design::profiles::PlanarProfileRef::SketchRegions { regions, .. } = selection else {
        return false;
    };
    let mut taken = Vec::new();
    for region in regions.as_slice() {
        let index = match region {
            SketchProfileRegion::Loops { loops } if loops.holes().is_empty() => {
                usize::try_from(loops.outer()).ok()
            }
            SketchProfileRegion::Trimmed {
                outer_boundary,
                hole_boundaries,
            } if hole_boundaries.is_empty() => {
                let boundary = sorted(outer_boundary.iter().map(|use_| &use_.entity).collect());
                (0..sketch.profiles.len()).find(|&index| {
                    !taken.contains(&index)
                        && sorted(
                            sketch.profiles[index]
                                .iter()
                                .map(|use_| &use_.entity)
                                .collect(),
                        ) == boundary
                })
            }
            _ => None,
        };
        match index {
            Some(index) if index < sketch.profiles.len() && !taken.contains(&index) => {
                taken.push(index);
            }
            _ => return false,
        }
    }
    taken.len() == sketch.profiles.len()
}

pub(crate) fn unprofiled_region_losses(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    mut unprofiled: Vec<(
        cadmpeg_ir::design::ids::SketchEntityId,
        cadmpeg_ir::report::loss::LossNote,
    )>,
    sketches: &[crate::design::sketches::Sketch],
    entities: &[crate::design::sketches::SketchEntity],
    tolerance: f64,
    caller_work: &crate::design::geometry::ProfileGeometryWork,
) -> Result<
    Vec<(
        cadmpeg_ir::design::ids::SketchEntityId,
        cadmpeg_ir::report::loss::LossNote,
    )>,
    cadmpeg_core::CodecError,
> {
    if unprofiled.is_empty() {
        return Ok(unprofiled);
    }
    let sketch_of: FastMap<_, _> = entities
        .iter()
        .map(|entity| (entity.id(), &entity.sketch))
        .collect();
    let candidates: FastSet<_> = unprofiled
        .iter()
        .filter_map(|(id, _)| sketch_of.get(id).copied())
        .collect();
    let work = caller_work.with_isolated_flags();
    let target_sketches: Vec<_> = sketches
        .iter()
        .filter(|sketch| candidates.contains(&sketch.id))
        .collect();
    let mut boundaries = FastSet::default();
    let results = work.fork_prefix(ctx, &target_sketches, |local_ctx, local, &sketch| {
        let regions = crate::design::geometry::atomic_sketch_regions(
            sketch, entities, tolerance, local, local_ctx,
        )
        .ok()?;
        let mut sketch_boundaries = Vec::new();
        if let Some(regions) = regions {
            for region in regions.iter() {
                sketch_boundaries.extend(region.boundary.iter().map(|use_| use_.entity.clone()));
            }
        }
        Some(sketch_boundaries)
    });
    let done = results.len();
    for sketch_boundaries in results {
        boundaries.extend(sketch_boundaries);
    }
    for &sketch in &target_sketches[done..] {
        if let Some(regions) =
            crate::design::geometry::atomic_sketch_regions(sketch, entities, tolerance, &work, ctx)?
        {
            for region in regions.iter() {
                boundaries.extend(region.boundary.iter().map(|use_| use_.entity.clone()));
            }
        }
    }
    caller_work.note_skips_of(&work);
    caller_work.finish_selection();
    for (id, note) in &mut unprofiled {
        if boundaries.contains(id) {
            *note = crate::loss::F3dLossCode::SketchCurveRegionBoundary.note(format!(
                "sketch entity {id}: a stored curve parameter interval bounds a closed planar region"
            ));
        }
    }
    Ok(unprofiled)
}

pub(crate) fn unprofiled_curve_losses(
    unprofiled: Vec<(
        cadmpeg_ir::design::ids::SketchEntityId,
        cadmpeg_ir::report::loss::LossNote,
    )>,
    extrusions: &[Extrusion<'_>],
    entities: &[crate::design::sketches::SketchEntity],
) -> Vec<cadmpeg_ir::report::loss::LossNote> {
    use crate::design::profiles::PlanarProfileRef;

    let mut selected = HashSet::new();
    for extrusion in extrusions {
        let Some(PlanarProfileRef::SketchRegions { sketch, regions }) = extrusion.profile.planar()
        else {
            continue;
        };
        for region in regions {
            selected.extend(region.trimmed_uses().map(|use_| (sketch, &use_.entity)));
        }
    }
    if selected.is_empty() {
        return unprofiled.into_iter().map(|(_, note)| note).collect();
    }
    let sketch_of: HashMap<_, _> = entities
        .iter()
        .map(|entity| (entity.id(), &entity.sketch))
        .collect();
    unprofiled
        .into_iter()
        .map(|(id, note)| {
            let in_selection = sketch_of
                .get(&id)
                .is_some_and(|sketch| selected.contains(&(*sketch, &id)));
            if in_selection {
                crate::loss::F3dLossCode::SketchCurveUnprofiledSelected.note(format!(
                    "sketch entity {id}: curve is not part of any closed profile loop; it bounds a region that an Extrude selects"
                ))
            } else {
                note
            }
        })
        .collect()
}

struct LiveProfileMembers {
    group: DesignConstructionOperandGroup,
    profile_curves:
        Vec<cadmpeg_f3d_native::records::topology::entity_selection::DesignProfileCurveSelection>,
    lost_members: Vec<u32>,
}

fn live_profile_members(
    group: &DesignConstructionOperandGroup,
    profile_curves: &[cadmpeg_f3d_native::records::topology::entity_selection::DesignProfileCurveSelection],
) -> Option<LiveProfileMembers> {
    native_stream(&group.id)?;
    let in_group =
        |selection: &cadmpeg_f3d_native::records::topology::entity_selection::DesignProfileCurveSelection| {
            selection_in_group(selection, group)
        };
    let mut live = Vec::new();
    let mut lost_members = Vec::new();
    let mut ordinals = HashMap::new();
    for (ordinal, member) in group.members().iter().enumerate() {
        let ordinal = u32::try_from(ordinal).ok()?;
        let lost = profile_curves.iter().any(|selection| {
            in_group(selection)
                && selection.group_member_ordinal == ordinal
                && selection.record_index == member.value
                && selection.reference_lost()
        });
        if lost {
            lost_members.push(member.value);
        } else {
            ordinals.insert(ordinal, u32::try_from(live.len()).ok()?);
            live.push(*member);
        }
    }
    if lost_members.is_empty() {
        return None;
    }
    let mut live_group = group.clone();
    live_group.try_set_members(live).ok()?;
    let profile_curves = profile_curves
        .iter()
        .filter(|selection| in_group(selection))
        .filter_map(|selection| {
            let ordinal = *ordinals.get(&selection.group_member_ordinal)?;
            let mut selection = selection.clone();
            selection.group_member_ordinal = ordinal;
            Some(selection)
        })
        .collect();
    Some(LiveProfileMembers {
        group: live_group,
        profile_curves,
        lost_members,
    })
}

#[cfg(test)]
fn resolve_entity_selection_profile(
    group: &DesignConstructionOperandGroup,
    resolution: &EntitySelectionPathResolution<'_>,
) -> Option<crate::design::profiles::ProfileRef> {
    let index = SketchCurveIndex::for_slice(resolution.curve_identities);
    resolve_entity_selection_profile_indexed(group, resolution, &index)
}

fn resolve_entity_selection_profile_indexed(
    group: &DesignConstructionOperandGroup,
    resolution: &EntitySelectionPathResolution<'_>,
    index: &SketchCurveIndex<'_>,
) -> Option<crate::design::profiles::ProfileRef> {
    use crate::design::profiles::{PlanarProfileRef, ProfileRef};

    if group.role() != DesignOperandRole::PROFILE {
        return None;
    }
    let mut has_selection = false;
    for selection in resolution
        .profile_curves
        .iter()
        .filter(|selection| selection_in_group(selection, group))
    {
        if selection.compact_references() {
            return None;
        }
        has_selection = true;
    }
    if has_selection {
        return resolve_profile_curve_regions_indexed(group, resolution, index);
    }
    let path = resolve_entity_selection_path_indexed(group, resolution, index)?;
    match path {
        PathCurves::Sketch { sketch, curves } => {
            let source = find_by_sketch_id(resolution.sketches, sketch.as_str())?;
            if let Some(profiles) = loops_of_curves(&source.profiles, &curves, only_loop) {
                return PlanarProfileRef::sketch_profiles(sketch, profiles)
                    .ok()
                    .map(ProfileRef::Planar);
            }
            let shared = curves
                .iter()
                .any(|curve| loops_using(&source.profiles, curve).nth(1).is_some());
            (!shared && !curves.is_empty()).then_some(ProfileRef::Planar(
                PlanarProfileRef::SketchEntities {
                    sketch,
                    entities: curves,
                },
            ))
        }
        PathCurves::Spatial { sketch, curves } => {
            let source = find_by_sketch_id(resolution.spatial_sketches, sketch.as_str())?;
            let profiles = loops_of_curves(&source.profiles, &curves, only_loop)?;
            ProfileRef::spatial_sketch_profiles(sketch, profiles).ok()
        }
    }
}

fn selects_sketch_curves(
    group: &DesignConstructionOperandGroup,
    profile_curves: &[cadmpeg_f3d_native::records::topology::entity_selection::DesignProfileCurveSelection],
) -> bool {
    profile_curves
        .iter()
        .any(|selection| selection_in_group(selection, group))
}

/// Whether a profile operand of `scope` selects curves of a Sketch that the
/// design does not hold.
fn names_absent_sketch(scope: &DesignParameterScope) -> bool {
    scope
        .extrude_native_profiles()
        .is_some_and(|profiles| profiles.iter().any(|profile| profile.sketch_absent))
}

fn historical_face_profile_selection(
    groups: &[&DesignExtrudeSelectionGroup],
    members: &[DesignExtrudeSelectionMember],
    previous_state_id: Option<i64>,
    scoped_histories: &[cadmpeg_f3d_native::history_records::AsmHistory],
    curved_face_note: &mut Option<cadmpeg_ir::report::loss::LossNote>,
    untyped_local_id_note: &mut Option<cadmpeg_ir::report::loss::LossNote>,
) -> Option<crate::design::profiles::PlanarProfileRef> {
    use crate::design::profiles::PlanarProfileRef;
    use cadmpeg_f3d_native::records::topology::body_recipe::AsmHistoricalEntityKind;

    const ALL_KINDS: [AsmHistoricalEntityKind; 9] = [
        AsmHistoricalEntityKind::Face,
        AsmHistoricalEntityKind::Loop,
        AsmHistoricalEntityKind::Coedge,
        AsmHistoricalEntityKind::Edge,
        AsmHistoricalEntityKind::Pcurve,
        AsmHistoricalEntityKind::Curve,
        AsmHistoricalEntityKind::Vertex,
        AsmHistoricalEntityKind::Point,
        AsmHistoricalEntityKind::Surface,
    ];

    let previous_state_id = previous_state_id?;
    let (history, state) = unique_history_state(scoped_histories, previous_state_id)?;
    let topology = history.topology(state)?;
    let stream = groups.first().and_then(|group| native_stream(&group.id))?;
    let carriers = face_profile_sets::FacePlanes::of(&topology);
    let mut selected_faces = Vec::new();
    let mut untyped_members = 0usize;
    for group in groups {
        if native_stream(&group.id) != Some(stream) {
            return None;
        }
        let group_members = member_run(group, members)?;
        let mut candidates = None::<FastSet<i64>>;
        for member in group_members {
            let member_faces = match &member.historical {
                Some(binding) => {
                    if !binding.state_ids.is_empty()
                        && !binding.state_ids.contains(&previous_state_id)
                    {
                        return None;
                    }
                    topology.entity_faces(binding.kind, binding.entity_ref, true, true)
                }
                None => {
                    let entity_ref = i64::try_from(member.local_id).ok()?;
                    let mut matched_faces = None::<FastSet<i64>>;
                    for kind in ALL_KINDS {
                        let found = topology.entity_faces(kind, entity_ref, true, true);
                        if !found.is_empty() && matched_faces.replace(found).is_some() {
                            return None;
                        }
                    }
                    untyped_members = untyped_members.checked_add(1_usize)?;
                    matched_faces?
                }
            };
            if member_faces.is_empty() {
                return None;
            }
            candidates = Some(match candidates {
                None => member_faces,
                Some(mut candidates) => {
                    candidates.retain(|face| member_faces.contains(face));
                    candidates
                }
            });
        }
        let mut candidates = candidates?.into_iter();
        let face = candidates.next()?;
        if candidates.next().is_some() {
            return None;
        }
        if carriers.is_curved(face) {
            *curved_face_note = Some(crate::loss::F3dLossCode::FeatureExtrudeProfileFaceCurved.note(format!(
                "Extrude profile group {}: its selection reads face {face} of the preceding state, which is on a curved carrier; the profile stays native.",
                group.id,
            )).about(&group.id));
            return None;
        }
        if !selected_faces.contains(&face) {
            selected_faces.push(face);
        }
    }
    if selected_faces.is_empty() {
        return None;
    }
    let group_ids: Vec<_> = groups.iter().map(|group| group.id.clone()).collect();
    let selected =
        PlanarProfileRef::historical_faces(previous_state_id, selected_faces, group_ids).ok()?;
    if untyped_members > 0 {
        *untyped_local_id_note = Some(
            crate::loss::F3dLossCode::FeatureProfileUntypedLocalIdAssumed.note(format!(
                "{untyped_members} Extrude selection member(s) had no historical entity kind and resolved uniquely by local_id across ASM entity kinds."
            )),
        );
    }
    Some(selected)
}

fn compose_same_sketch_profile_group(
    scope: &DesignParameterScope,
    sketch: &crate::design::sketches::Sketch,
    sketch_id: &cadmpeg_ir::design::ids::SketchId,
    curve_identities: &[SketchCurveIdentity],
    sketch_entities: &[crate::design::sketches::SketchEntity],
    scoped_resolution: ScopedExtrudeProfileResolution<'_>,
) -> Result<Option<crate::design::profiles::ProfileRef>, CodecError> {
    use crate::design::profiles::ProfileRef;

    let assumed_before = scoped_resolution.profile_work.assumed();
    let inferred_before = scoped_resolution.profile_work.inferred_counts();
    let outcome = (|| -> Result<Option<ProfileRef>, CodecError> {
        let Some(stream) = native_stream(&scope.id) else {
            return Ok(None);
        };
        let Some(profiles) = scope.extrude_native_profiles() else {
            return Ok(None);
        };
        let mut resolved = Vec::new();
        for operand in profiles {
            let Some(selected) = region_members::resolve(
                stream,
                operand,
                sketch,
                curve_identities,
                sketch_entities,
                scoped_resolution,
                region_members::Reading::ASSUMED,
            )?
            else {
                return Ok(None);
            };
            resolved.push(ProfileRef::Planar(selected));
        }
        Ok(merge_resolved_profile_selections(sketch_id, &resolved))
    })();
    if !matches!(outcome, Ok(Some(_))) {
        scoped_resolution.profile_work.set_assumed(assumed_before);
        scoped_resolution
            .profile_work
            .set_inferred_counts(inferred_before);
    }
    outcome
}

#[derive(Debug, Clone, PartialEq)]
pub(in crate::design) enum ResolvedProfileSelection {
    Loops(Vec<u32>),
    Regions(Vec<crate::design::profiles::SketchProfileRegion>),
}

fn selects_explicit_regions(
    merged: &crate::design::profiles::ProfileRef,
    sketch: &cadmpeg_ir::design::ids::SketchId,
    explicit: &[crate::design::profiles::SketchProfileRegion],
) -> bool {
    use crate::design::profiles::{PlanarProfileRef, ProfileRef};

    let ProfileRef::Planar(PlanarProfileRef::SketchRegions {
        sketch: merged_sketch,
        regions,
    }) = merged
    else {
        return false;
    };
    let regions = regions.as_slice();
    merged_sketch == sketch
        && regions.len() == explicit.len()
        && explicit.iter().all(|region| regions.contains(region))
}

fn merge_resolved_profile_selections(
    sketch: &cadmpeg_ir::design::ids::SketchId,
    selections: &[crate::design::profiles::ProfileRef],
) -> Option<crate::design::profiles::ProfileRef> {
    use crate::design::profiles::{PlanarProfileRef, ProfileRef};

    let selections: Vec<_> = selections
        .iter()
        .map(|selection| match selection {
            ProfileRef::Planar(PlanarProfileRef::SketchProfiles {
                sketch: selected,
                profiles,
            }) if selected == sketch => Some(ResolvedProfileSelection::Loops(
                profiles.as_slice().to_vec(),
            )),
            ProfileRef::Planar(PlanarProfileRef::SketchRegions {
                sketch: selected,
                regions,
            }) if selected == sketch => Some(ResolvedProfileSelection::Regions(
                regions.as_slice().to_vec(),
            )),
            _ => None,
        })
        .collect();
    let joined = match ordered_unique_profile_selections(&selections)? {
        ResolvedProfileSelection::Loops(profiles) => {
            PlanarProfileRef::sketch_profiles(sketch.clone(), profiles)
        }
        ResolvedProfileSelection::Regions(regions) => {
            PlanarProfileRef::sketch_regions(sketch.clone(), regions)
        }
    };
    joined.ok().map(ProfileRef::Planar)
}

#[derive(Debug, Clone, Copy)]
pub(super) struct ExtrudeTransition {
    pub(super) history_state_id: Option<i64>,
    pub(super) previous_history_state_id: Option<i64>,
    pub(super) cut: bool,
    pub(super) reach: Option<f64>,
}

pub(super) fn resolved_extrude_profile_selection(
    sketch_id: &cadmpeg_ir::design::ids::SketchId,
    group: &DesignExtrudeSelectionGroup,
    members: &[DesignExtrudeSelectionMember],
    sketch: &crate::design::sketches::Sketch,
    resolution: ScopedExtrudeProfileResolution<'_>,
    transition: ExtrudeTransition,
    state_indexes: &StateIndexStore,
) -> Result<crate::design::profiles::ProfileRef, CodecError> {
    use crate::design::profiles::{PlanarProfileRef, ProfileRef};

    let ExtrudeTransition {
        history_state_id,
        previous_history_state_id,
        cut,
        reach,
    } = transition;

    let member_run = member_run(group, members);
    let picked_curves = member_run.as_ref().and_then(|run| {
        run.iter()
            .map(|member| {
                let (primary, secondary) = picked_curve(member)?;
                Some(cadmpeg_f3d_native::ids::neutral_sketch_curve_id(
                    sketch_id, primary, secondary,
                ))
            })
            .collect::<Option<Vec<_>>>()
    });
    let mut resolved_profiles = picked_curves
        .as_ref()
        .and_then(|curves| loops_of_curves(&sketch.profiles, curves, only_loop))
        .map(ResolvedProfileSelection::Loops);
    if let (None, Some(run)) = (&resolved_profiles, &member_run) {
        resolved_profiles = historical_selection_regions(
            run,
            sketch,
            resolution.entities,
            resolution.histories,
            resolution.linear_tolerance,
            resolution.profile_work,
            resolution.ctx,
        )?;
    }
    let inferred_before_transition = resolution.profile_work.inferred_counts();
    let assumed_before_transition = resolution.profile_work.assumed();
    if resolved_profiles.is_none() {
        if let (Some(state_id), Some(previous_state_id)) =
            (history_state_id, previous_history_state_id)
        {
            resolved_profiles = transition_profile_selection(
                sketch,
                resolution,
                state_id,
                previous_state_id,
                state_indexes,
            )?;
        }
    }
    if let (Some(state_id), Some(previous_state_id)) = (history_state_id, previous_history_state_id)
    {
        let (proven, cap_assumptions) = resolution.profile_work.reading(|| {
            if let Some(proven) = cap_regions::cap_profile_selection(
                sketch,
                resolution,
                (state_id, previous_state_id),
                resolved_profiles.as_ref(),
                cap_regions::CapPlane::Farthest { reach },
            )? {
                return Ok::<_, CodecError>(Some(proven));
            }
            if let Some(proven) = cap_regions::removed_regions(
                sketch,
                resolution,
                (state_id, previous_state_id),
                resolved_profiles.as_ref(),
                cap_regions::RemovedScope::StoredProfile,
            )? {
                return Ok(Some(proven));
            }
            if cut {
                return cap_regions::removed_regions(
                    sketch,
                    resolution,
                    (state_id, previous_state_id),
                    resolved_profiles.as_ref(),
                    cap_regions::RemovedScope::BeyondProfile,
                );
            }
            Ok(None)
        });
        if let Some(proven) = proven? {
            resolution
                .profile_work
                .set_inferred_counts(inferred_before_transition);
            resolution
                .profile_work
                .set_assumed(assumed_before_transition);
            resolution.profile_work.assume(cap_assumptions);
            resolved_profiles = Some(proven);
        }
    }
    if let (None, Some(curves)) = (&resolved_profiles, &picked_curves) {
        let shortest = |using: &[u32]| {
            using
                .iter()
                .copied()
                .min_by_key(|index| sketch.profiles[index_from_u32(*index)].len())
        };
        resolved_profiles = loops_of_curves(&sketch.profiles, curves, shortest)
            .map(ResolvedProfileSelection::Loops);
        if resolved_profiles.is_some() {
            resolution.profile_work.note(ProfileNotes::SHORTEST_LOOP);
        }
    }
    let has_text = resolution.entities.iter().any(|entity| {
        entity.sketch == sketch.id
            && !entity.construction
            && matches!(entity.geometry, SketchGeometry::Text(_))
    });
    if resolved_profiles.is_none() && sketch.profiles.len() == 1 && !has_text {
        resolved_profiles = Some(ResolvedProfileSelection::Loops(vec![0]));
    }
    let profile = match resolved_profiles {
        Some(ResolvedProfileSelection::Loops(profiles)) => {
            match PlanarProfileRef::sketch_profiles(sketch_id.clone(), profiles) {
                Ok(profile) => profile,
                Err(_) => PlanarProfileRef::Native(group.id.clone()),
            }
        }
        Some(ResolvedProfileSelection::Regions(regions)) => {
            match PlanarProfileRef::sketch_regions(sketch_id.clone(), regions) {
                Ok(profile) => profile,
                Err(_) => PlanarProfileRef::Native(group.id.clone()),
            }
        }
        None => {
            let id = group.id.clone();
            let ids = vec![id];
            match PlanarProfileRef::sketch_selection(sketch_id.clone(), ids) {
                Ok(profile) => profile,
                Err(_) => PlanarProfileRef::Native(group.id.clone()),
            }
        }
    };
    Ok(ProfileRef::Planar(profile))
}

fn resolve_historical_faces_to_sketch(
    face_ids: &[i64],
    sketches: &[crate::design::sketches::Sketch],
    resolution: ScopedExtrudeProfileResolution<'_>,
    histories: &[cadmpeg_f3d_native::history_records::AsmHistory],
    state_id: i64,
    previous_state_id: i64,
    face_points_cache: Option<&FacePointsCache<'_>>,
) -> Option<(String, String, Option<f64>, Option<f64>)> {
    let (prev_history, prev_state) = unique_history_state(histories, previous_state_id)?;
    let prev_topology = prev_history.topology(prev_state)?;
    if face_ids.is_empty() {
        return None;
    }
    let prev_index = match face_points_cache {
        Some(cache) => cache.state_for(prev_history, prev_state)?,
        None => Arc::new(StateIndex::new(Arc::clone(&prev_topology))),
    };
    let first_face = face_ids[0];
    let face_surface = prev_index
        .face_surfaces()
        .first(first_face)
        .map(|fs| fs.carrier)
        .or_else(|| {
            prev_history
                .states()
                .iter()
                .filter_map(|s| prev_history.topology(s))
                .find_map(|t| {
                    t.face_surfaces
                        .iter()
                        .find(|fs| fs.entity == first_face)
                        .map(|fs| fs.carrier)
                })
        });
    let face_plane = face_surface.and_then(|s| {
        prev_index.surface_planes().first(s).cloned().or_else(|| {
            prev_history
                .states()
                .iter()
                .filter_map(|st| prev_history.topology(st))
                .find_map(|t| t.surface_planes.iter().find(|sp| sp.surface == s).cloned())
        })
    });
    let face_verts = match face_points_cache {
        Some(cache) => cache
            .for_state(prev_history, prev_state)?
            .stated_many(face_ids),
        None => {
            let mut face_verts = Vec::new();
            for &fid in face_ids {
                for pt in prev_index.stated_face_points(fid) {
                    if !face_verts.contains(&pt) {
                        face_verts.push(pt);
                    }
                }
            }
            face_verts
        }
    };

    let face_loops = prev_index.face_loops();
    let loop_coedges = prev_index.loop_coedges();
    let coedges = prev_index.coedges();
    let edge_curves = prev_index.edge_curves();
    let curve_axes = prev_index.curve_axes();
    let edge_vertices = prev_index.edge_vertices();
    let edge_of = |coedge: i64| coedges.sole(coedge).map(|row| row.edge);
    let axis_of = |edge: i64| {
        let axis = curve_axes.sole(edge_curves.sole(edge)?.carrier?)?;
        let radius = edge_vertices
            .at_most_one(edge)
            .ok()
            .flatten()
            .and_then(|v| {
                let point = prev_index.sole_vertex_position(v.start_vertex)?;
                let norm = axis.direction.norm();
                if norm <= 0.0 {
                    return None;
                }
                let unit = Vector3::new(
                    axis.direction.x / norm,
                    axis.direction.y / norm,
                    axis.direction.z / norm,
                );
                Some(point.vector_from(axis.origin).cross(unit).norm())
            });
        Some((axis.origin, axis.direction, radius))
    };
    let mut face_edges = FastSet::default();
    let mut circle_axes = Vec::new();
    for &face in face_ids {
        let loops = face_loops.sole(face);
        for &loop_ in loops.into_iter().flat_map(|row| &row.member_refs) {
            let Some(coedges) = loop_coedges.sole(loop_) else {
                continue;
            };
            face_edges.extend(coedges.member_refs.iter().filter_map(|&id| edge_of(id)));
            if let [coedge] = coedges.member_refs[..] {
                if let Some(axis) = edge_of(coedge).and_then(axis_of) {
                    if !circle_axes.contains(&axis) {
                        circle_axes.push(axis);
                    }
                }
            }
        }
    }
    let adjacent_loops: FastSet<i64> = prev_topology
        .loop_coedges
        .iter()
        .filter(|row| {
            let mut edges = row.member_refs.iter().filter_map(|&id| edge_of(id));
            edges.any(|edge| face_edges.contains(&edge))
        })
        .map(|row| row.owner_ref)
        .collect();
    let mut adjacent_faces = Vec::new();
    for row in &prev_topology.face_loops {
        if row.member_refs.iter().any(|id| adjacent_loops.contains(id))
            && !face_ids.contains(&row.owner_ref)
            && !adjacent_faces.contains(&row.owner_ref)
        {
            adjacent_faces.push(row.owner_ref);
        }
    }

    let mut best_match: Option<BestSketchMatch<'_>> = None;
    let mut best_match_inferred_delta = (0_usize, 0_usize);
    for candidate_sketch in sketches.iter().rev() {
        let crate::design::sketches::SketchFrame {
            origin: sk_origin,
            normal: sk_normal,
            ..
        } = candidate_sketch.frame;
        if let Some(fp) = &face_plane {
            if !axes_parallel(fp.normal, *sk_normal.as_raw(), resolution.angular_tolerance) {
                continue;
            }
        } else if let Some((_, axis_dir, _)) = circle_axes.first() {
            if !axes_parallel(*axis_dir, *sk_normal.as_raw(), resolution.angular_tolerance) {
                continue;
            }
        } else if let Some(first_pt) = face_verts.first() {
            let all_coplanar_with_sketch = face_verts.iter().all(|pt| {
                let d = pt.vector_from(*first_pt).dot(*sk_normal.as_raw());
                d.abs() <= resolution.linear_tolerance * 10.0
            });
            if !all_coplanar_with_sketch {
                continue;
            }
        }
        let signed_plane_offset = face_verts
            .first()
            .or_else(|| circle_axes.first().map(|(c, _, _)| c))
            .or_else(|| face_plane.as_ref().map(|fp| &fp.origin))
            .map(|pt| pt.vector_from(*sk_origin).dot(*sk_normal.as_raw()));
        let Some(dist) = historical_extrude_to_distance(
            candidate_sketch,
            signed_plane_offset.unwrap_or(0.0),
            histories,
            state_id,
            previous_state_id,
            resolution.angular_tolerance,
        ) else {
            continue;
        };
        if dist.abs() <= resolution.linear_tolerance {
            continue;
        }
        let mut matched_loops = Vec::new();
        if !circle_axes.is_empty() {
            for &(c_origin, _, edge_radius) in &circle_axes {
                let p2 = candidate_sketch.frame.project(c_origin);
                for (idx, prof) in candidate_sketch.profiles.iter().enumerate() {
                    if prof.len() != 1 {
                        continue;
                    }
                    let Ok(idx_u32) = u32::try_from(idx) else {
                        continue;
                    };
                    let matches_circle = prof.iter().any(|use_| {
                        resolution
                            .profile_work
                            .find_entity(resolution.entities, &use_.entity)
                            .filter(|e| e.sketch == candidate_sketch.id)
                            .is_some_and(|e| match &e.geometry {
                                SketchGeometry::Curve(PlanarCurve::Circle { center, radius }) => {
                                    let du = p2.u - center.u;
                                    let dv = p2.v - center.v;
                                    du.hypot(dv) <= resolution.linear_tolerance * 10.0
                                        && edge_radius.is_none_or(|r| {
                                            (r - radius.get()).abs()
                                                <= resolution.linear_tolerance * 10.0
                                        })
                                }
                                _ => false,
                            })
                    });
                    if matches_circle && !matched_loops.contains(&idx_u32) {
                        matched_loops.push(idx_u32);
                    }
                }
            }
        }
        if matched_loops.is_empty() && !face_verts.is_empty() {
            let mut all_verts_matched = true;
            for &pt in &face_verts {
                let p2 = candidate_sketch.frame.project(pt);
                let mut vert_loops = Vec::new();
                for (idx, prof) in candidate_sketch.profiles.iter().enumerate() {
                    let Ok(idx_u32) = u32::try_from(idx) else {
                        continue;
                    };
                    let on_prof = prof.iter().any(|use_| {
                        resolution
                            .profile_work
                            .find_entity(resolution.entities, &use_.entity)
                            .filter(|e| e.sketch == candidate_sketch.id)
                            .is_some_and(|e| {
                                let is_round = matches!(
                                    &e.geometry,
                                    SketchGeometry::Curve(
                                        PlanarCurve::Circle { .. }
                                            | PlanarCurve::Arc { .. }
                                            | PlanarCurve::Ellipse { .. }
                                    )
                                );
                                (is_round || face_verts.len() >= 3)
                                    && point_on_sketch_curve(
                                        p2,
                                        &e.geometry,
                                        resolution.linear_tolerance,
                                    )
                            })
                    });
                    if on_prof {
                        vert_loops.push(idx_u32);
                    }
                }
                if vert_loops.is_empty() {
                    all_verts_matched = false;
                    break;
                }
                for l in vert_loops {
                    if !matched_loops.contains(&l) {
                        matched_loops.push(l);
                    }
                }
            }
            if !all_verts_matched {
                matched_loops.clear();
            }
        }
        if matched_loops.is_empty() && !adjacent_faces.is_empty() {
            for &adj_face in &adjacent_faces {
                let cyl = inserted_cylindrical_profile_selection(
                    candidate_sketch,
                    resolution.entities,
                    &prev_index,
                    adj_face,
                    resolution.linear_tolerance,
                    resolution.angular_tolerance,
                );
                if let Some(ResolvedProfileSelection::Loops(loops)) = cyl {
                    for l in loops {
                        if !matched_loops.contains(&l) {
                            matched_loops.push(l);
                        }
                    }
                }
            }
        }
        let mut candidate_inferred_delta = (0_usize, 0_usize);
        if matched_loops.is_empty() {
            let before = resolution.profile_work.inferred_counts();
            let local_store;
            let store = match face_points_cache {
                Some(cache) => cache.store,
                None => {
                    local_store = StateIndexStore::default();
                    &local_store
                }
            };
            let delta = if let Ok(Some(ResolvedProfileSelection::Loops(loops))) =
                transition_profile_selection(
                    candidate_sketch,
                    resolution,
                    state_id,
                    previous_state_id,
                    store,
                ) {
                matched_loops = loops;
                let after = resolution.profile_work.inferred_counts();
                Some((after.0.checked_sub(before.0), after.1.checked_sub(before.1)))
            } else {
                None
            };
            resolution.profile_work.set_inferred_counts(before);
            if let Some((hole_delta, region_delta)) = delta {
                candidate_inferred_delta = (hole_delta?, region_delta?);
            }
        }
        if !matched_loops.is_empty() {
            matched_loops.sort_unstable();
            let plane_dist = signed_plane_offset.map_or(f64::INFINITY, f64::abs);
            if best_match
                .as_ref()
                .is_none_or(|best| plane_dist < best.plane_dist)
            {
                best_match = Some(BestSketchMatch {
                    plane_dist,
                    signed_plane_offset,
                    sketch: candidate_sketch,
                    loops: matched_loops,
                    dist,
                });
                best_match_inferred_delta = candidate_inferred_delta;
            }
        }
    }
    if let Some(BestSketchMatch {
        signed_plane_offset,
        sketch: candidate_sketch,
        loops: matched_loops,
        dist,
        ..
    }) = best_match
    {
        let cur = resolution.profile_work.inferred_counts();
        resolution.profile_work.set_inferred_counts((
            cur.0.checked_add(best_match_inferred_delta.0)?,
            cur.1.checked_add(best_match_inferred_delta.1)?,
        ));
        let prof_str = matched_loops
            .iter()
            .map(u32::to_string)
            .collect::<Vec<_>>()
            .join(",");
        return Some((
            candidate_sketch.id.as_str().to_string(),
            prof_str,
            signed_plane_offset,
            Some(dist),
        ));
    }
    None
}

struct BestSketchMatch<'a> {
    plane_dist: f64,
    signed_plane_offset: Option<f64>,
    sketch: &'a crate::design::sketches::Sketch,
    loops: Vec<u32>,
    dist: f64,
}

struct DistanceStepIndexes<'a> {
    transition: &'a cadmpeg_f3d_native::history_records::AsmHistoricalTransition,
    topology: &'a cadmpeg_f3d_native::history_records::AsmHistoricalTopology,
    point_positions: KeyedRows<'a, cadmpeg_f3d_native::history_records::AsmHistoricalPoint>,
    curve_axes: KeyedRows<'a, cadmpeg_f3d_native::history_records::AsmHistoricalCurveAxis>,
    surface_planes: KeyedRows<'a, cadmpeg_f3d_native::history_records::AsmHistoricalPlane>,
}

fn axis_alignment(direction: Vector3, normal: Vector3) -> f64 {
    let norm = direction.norm();
    if norm > 0.0 {
        (direction.x * normal.x + direction.y * normal.y + direction.z * normal.z).abs() / norm
    } else {
        0.0
    }
}

fn axes_parallel(direction: Vector3, normal: Vector3, angular_tolerance: f64) -> bool {
    let Some(dir) = cadmpeg_ir::scalar::UnitVector3::normalized(direction) else {
        return false;
    };
    let Some(norm) = cadmpeg_ir::scalar::UnitVector3::normalized(normal) else {
        return false;
    };
    cadmpeg_ir::topology::parallel::directions(dir, norm, angular_tolerance.sin()).is_some()
}

#[derive(Clone, Copy)]
enum ChainLimit {
    MaxSteps(usize),
    MaxChangedOrEmpty(usize),
    EmptyOnly,
}

/// Whether a transition changes no body. It can set tags on faces and edges.
fn is_empty_transition(
    transition: &cadmpeg_f3d_native::history_records::AsmHistoricalTransition,
) -> bool {
    transition.rows.changes_tags_alone() && topology_delta_keeps_entities(&transition.topology)
}

/// Walk parent states from `end_state` back to `previous_state_id` under
/// `limit`. Returns `None` when the chain stops, violates `limit`, or fails to
/// reach `previous_state_id`.
fn state_chain_back<'a>(
    history: &'a cadmpeg_f3d_native::history_records::AsmHistory,
    end_state: &'a cadmpeg_f3d_native::history_records::AsmDeltaState,
    previous_state_id: i64,
    limit: ChainLimit,
) -> Option<Vec<(&'a cadmpeg_f3d_native::history_records::AsmDeltaState, i64)>> {
    let max_total = match limit {
        ChainLimit::MaxSteps(n) => n,
        ChainLimit::MaxChangedOrEmpty(_) | ChainLimit::EmptyOnly => history.states().len(),
    };
    let mut chain = Vec::new();
    let mut changed = 0usize;
    let mut cur = end_state;
    while cur.state_id != previous_state_id && chain.len() < max_total {
        let transition = cur.transition.as_ref()?;
        let prev_id = transition.previous_state_id?;
        if !chain.is_empty() {
            let empty = is_empty_transition(transition);
            match limit {
                ChainLimit::MaxSteps(_) => {}
                ChainLimit::EmptyOnly if !empty => return None,
                ChainLimit::MaxChangedOrEmpty(max_changed) if !empty => {
                    changed = changed.checked_add(1_usize)?;
                    if changed >= max_changed {
                        return None;
                    }
                }
                ChainLimit::MaxChangedOrEmpty(_) | ChainLimit::EmptyOnly => {}
            }
        }
        chain.push((cur, prev_id));
        if prev_id == previous_state_id {
            break;
        }
        cur = history.states().iter().find(|s| s.state_id == prev_id)?;
    }
    (chain.last().map(|(_, p)| *p) == Some(previous_state_id)).then_some(chain)
}

pub(crate) fn historical_extrude_to_distance(
    sketch: &crate::design::sketches::Sketch,
    start_offset: f64,
    histories: &[cadmpeg_f3d_native::history_records::AsmHistory],
    state_id: i64,
    previous_state_id: i64,
    angular_tolerance: f64,
) -> Option<f64> {
    let crate::design::sketches::SketchFrame {
        origin: sketch_origin,
        normal: sketch_normal,
        ..
    } = sketch.frame;
    let (history, end_state) = unique_history_state(histories, state_id)?;
    let end_topology = history.topology(end_state)?;
    let end_points = cadmpeg_f3d_native::history_records::FamilySlots::new(&end_topology.points);
    let end_curves = cadmpeg_f3d_native::history_records::FamilySlots::new(&end_topology.curves);
    let end_surfaces =
        cadmpeg_f3d_native::history_records::FamilySlots::new(&end_topology.surfaces);
    let chain = state_chain_back(
        history,
        end_state,
        previous_state_id,
        ChainLimit::MaxSteps(8),
    )?;
    let signed_dist = |p: Point3| -> f64 {
        ((p.x - sketch_origin.x) * sketch_normal.x
            + (p.y - sketch_origin.y) * sketch_normal.y
            + (p.z - sketch_origin.z) * sketch_normal.z)
            - start_offset
    };
    let mut best: f64 = 0.0;
    let update_best = |best: &mut f64, d: f64| {
        if d.abs() > 0.1 && (*best == 0.0 || d.abs() < best.abs()) {
            *best = d;
        }
    };
    let held =
        cadmpeg_f3d_native::history_records::HeldTopologies::new(std::slice::from_ref(history));
    let step_indexes: Vec<DistanceStepIndexes<'_>> = chain
        .iter()
        .filter_map(|&(step_state, _)| {
            let transition = step_state.transition.as_ref()?;
            let topology = held.topology(history, step_state)?;
            Some(DistanceStepIndexes {
                transition,
                topology,
                point_positions: KeyedRows::new(&topology.point_positions),
                curve_axes: KeyedRows::new(&topology.curve_axes),
                surface_planes: KeyedRows::new(&topology.surface_planes),
            })
        })
        .collect();
    let axis_align = |direction: Vector3| axis_alignment(direction, *sketch_normal.as_raw());
    for step in &step_indexes {
        for &pt_id in &step.transition.topology.points.inserted {
            if !end_points.contains(pt_id) {
                continue;
            }
            if let Some(p) = step.point_positions.first(pt_id).map(|p| p.position) {
                update_best(&mut best, signed_dist(p));
            }
        }
        for &curve_id in &step.transition.topology.curves.inserted {
            if !end_curves.contains(curve_id) {
                continue;
            }
            if let Some(ca) = step.curve_axes.first(curve_id) {
                if axes_parallel(ca.direction, *sketch_normal.as_raw(), angular_tolerance) {
                    update_best(&mut best, signed_dist(ca.origin));
                }
            }
        }
        for &surf_id in &step.transition.topology.surfaces.inserted {
            if !end_surfaces.contains(surf_id) {
                continue;
            }
            if let Some(sp) = step.surface_planes.first(surf_id) {
                if axes_parallel(sp.normal, *sketch_normal.as_raw(), angular_tolerance) {
                    update_best(&mut best, signed_dist(sp.origin));
                }
            }
        }
    }
    if best.abs() <= 1.0e-4 {
        for step in &step_indexes {
            let surface_cylinders = KeyedRows::new(&step.topology.surface_cylinders);
            let max_cyl_r = step
                .transition
                .topology
                .surfaces
                .inserted
                .iter()
                .filter_map(|&sid| surface_cylinders.first(sid).map(|c| c.radius))
                .fold(0.0_f64, f64::max);
            for &curve_id in &step.transition.topology.curves.inserted {
                if !end_curves.contains(curve_id) {
                    continue;
                }
                if let Some(ca) = step.curve_axes.first(curve_id) {
                    let align = axis_align(ca.direction);
                    if align > 0.35 {
                        let d = signed_dist(ca.origin);
                        if d.abs() > 0.1 {
                            let tan_theta = (1.0 - align * align).max(0.0).sqrt() / align;
                            let d_adj = d + d.signum() * max_cyl_r * tan_theta;
                            update_best(&mut best, d_adj);
                        }
                    }
                }
            }
        }
    }
    if best.abs() > 1.0e-4 {
        return Some(best);
    }
    None
}

pub(in crate::design) fn transition_profile_selection(
    sketch: &crate::design::sketches::Sketch,
    resolution: ScopedExtrudeProfileResolution<'_>,
    state_id: i64,
    previous_state_id: i64,
    state_indexes: &StateIndexStore,
) -> Result<Option<ResolvedProfileSelection>, CodecError> {
    let Some((history, end_state)) = unique_history_state(resolution.histories, state_id) else {
        return Ok(None);
    };
    let Some(chain) = state_chain_back(
        history,
        end_state,
        previous_state_id,
        ChainLimit::MaxChangedOrEmpty(8),
    ) else {
        return Ok(None);
    };
    let inferred_before = resolution.profile_work.inferred_counts();
    let step_selections = chain
        .iter()
        .map(|(step_state, step_prev_id)| {
            let before_step = resolution.profile_work.inferred_counts();
            let sel = resolution.profile_work.reusing_arrangement(
                sketch,
                resolution.entities,
                resolution.linear_tolerance,
                || {
                    transition_profile_selection_step(
                        sketch,
                        resolution,
                        history,
                        step_state,
                        *step_prev_id,
                        state_indexes,
                    )
                },
            )?;
            let after_step = resolution.profile_work.inferred_counts();
            resolution.profile_work.set_inferred_counts(before_step);
            let step_delta = (
                after_step.0.checked_sub(before_step.0).ok_or_else(|| {
                    CodecError::malformed("inferred hole count decreased during transition check")
                })?,
                after_step.1.checked_sub(before_step.1).ok_or_else(|| {
                    CodecError::malformed("inferred region count decreased during transition check")
                })?,
            );
            Ok((sel, step_delta))
        })
        .collect::<Result<Vec<_>, CodecError>>()?;

    for (i, (sel_opt, _)) in step_selections.iter().enumerate() {
        let Some(sel) = sel_opt.as_ref() else {
            continue;
        };
        let others_agree_or_preserve =
            chain
                .iter()
                .zip(&step_selections)
                .enumerate()
                .all(|(j, ((s, _), (other_sel, _)))| {
                    if j == i || other_sel.as_ref() == Some(sel) {
                        true
                    } else if let Some(t) = s.transition.as_ref() {
                        is_empty_transition(t)
                    } else {
                        false
                    }
                });
        if others_agree_or_preserve {
            let hole_inferred = usize::from(
                step_selections
                    .iter()
                    .any(|(other_sel, d)| other_sel.as_ref() == Some(sel) && d.0 > 0),
            );
            let region_inferred = usize::from(
                step_selections
                    .iter()
                    .any(|(other_sel, d)| other_sel.as_ref() == Some(sel) && d.1 > 0),
            );
            let cur = resolution.profile_work.inferred_counts();
            let holes = cur
                .0
                .checked_add(hole_inferred)
                .ok_or_else(|| CodecError::malformed("inferred hole count overflows usize"))?;
            let regions = cur
                .1
                .checked_add(region_inferred)
                .ok_or_else(|| CodecError::malformed("inferred region count overflows usize"))?;
            resolution
                .profile_work
                .set_inferred_counts((holes, regions));
            return Ok(Some(sel.clone()));
        }
    }
    resolution.profile_work.set_inferred_counts(inferred_before);
    Ok(None)
}

fn transition_profile_selection_step(
    sketch: &crate::design::sketches::Sketch,
    resolution: ScopedExtrudeProfileResolution<'_>,
    history: &cadmpeg_f3d_native::history_records::AsmHistory,
    state: &cadmpeg_f3d_native::history_records::AsmDeltaState,
    previous_state_id: i64,
    state_indexes: &StateIndexStore,
) -> Result<Option<ResolvedProfileSelection>, CodecError> {
    macro_rules! geometric {
        ($value:expr) => {
            match $value {
                Some(value) => value,
                None => return Ok(None),
            }
        };
    }
    let entities = resolution.entities;
    let profile_work = resolution.profile_work;
    let face_points = geometric!(state_indexes.get(history, state));
    let inserted_faces = &geometric!(state.transition.as_ref())
        .topology
        .faces
        .inserted;
    let prev_state_opt = history
        .states()
        .iter()
        .find(|s| s.state_id == previous_state_id);
    let prev_topology_opt = prev_state_opt.and_then(|s| history.topology(s));
    let tolerance = resolution.linear_tolerance;
    let mut cylindrical_selections = Vec::new();
    let mut cyl_counts: FastMap<u32, usize> = FastMap::default();
    for face in inserted_faces {
        let selection = inserted_cylindrical_profile_selection(
            sketch,
            entities,
            &face_points,
            *face,
            tolerance,
            resolution.angular_tolerance,
        );
        if let Some(ResolvedProfileSelection::Loops(ref loops)) = selection {
            for &l in loops {
                let count = cyl_counts.entry(l).or_insert(0_usize);
                *count = count.checked_add(1_usize).ok_or_else(|| {
                    CodecError::malformed("cylindrical profile count overflows usize")
                })?;
            }
        }
        cylindrical_selections.push(selection);
    }
    let mut prev_cyl_counts: FastMap<u32, usize> = FastMap::default();
    if cyl_counts.len() > 1 {
        if let (Some(prev_state), Some(prev_topo)) = (prev_state_opt, &prev_topology_opt) {
            let prev_points = geometric!(state_indexes.get(history, prev_state));
            for fl in &prev_topo.face_loops {
                if let Some(ResolvedProfileSelection::Loops(loops)) =
                    inserted_cylindrical_profile_selection(
                        sketch,
                        entities,
                        &prev_points,
                        fl.owner_ref,
                        tolerance,
                        resolution.angular_tolerance,
                    )
                {
                    for l in loops {
                        let count = prev_cyl_counts.entry(l).or_insert(0_usize);
                        *count = count.checked_add(1_usize).ok_or_else(|| {
                            CodecError::malformed(
                                "previous cylindrical profile count overflows usize",
                            )
                        })?;
                    }
                }
            }
        }
    }
    let mut cyl_loops = Vec::new();
    for selection in cylindrical_selections.iter().flatten() {
        let ResolvedProfileSelection::Loops(selected) = selection else {
            continue;
        };
        for &profile in selected {
            let cur_count = cyl_counts.get(&profile).copied().unwrap_or(0);
            let prev_count = prev_cyl_counts.get(&profile).copied().unwrap_or(0);
            if cur_count > prev_count && !cyl_loops.contains(&profile) {
                cyl_loops.push(profile);
            }
        }
    }
    let crate::design::sketches::SketchFrame {
        origin: sk_origin,
        normal: sk_normal,
        ..
    } = sketch.frame;
    let face_has_off_plane_point = |face: i64| -> bool {
        face_points
            .stated_face_points(face)
            .into_iter()
            .any(|pt| pt.vector_from(*sk_origin).dot(*sk_normal.as_raw()).abs() > tolerance)
    };
    let has_prior_faces = prev_topology_opt
        .as_ref()
        .is_some_and(|pt| !pt.faces.is_empty());
    let any_off_plane_face = inserted_faces.iter().any(|&f| face_has_off_plane_point(f));
    let only_circular_faces = !cyl_loops.is_empty()
        && inserted_faces
            .iter()
            .zip(&cylindrical_selections)
            .all(|(face, cyl_sel)| {
                cyl_sel.is_some()
                    || (has_prior_faces && any_off_plane_face && !face_has_off_plane_point(*face))
                    || face_points
                        .complete_face_points(*face)
                        .is_none_or(|pts| pts.len() <= 2)
            });
    if only_circular_faces {
        let rings = BodyCircleRings {
            sketch,
            entities,
            face_points: &face_points,
            previous: prev_topology_opt.as_deref(),
            inserted_faces,
            cyl_loops: &cyl_loops,
            tolerance,
            angular_tolerance: resolution.angular_tolerance,
        };
        if let Some(regions) = rings_from_body_to_sketch_circle(rings) {
            resolution
                .profile_work
                .record(ProfileNotes::BODY_CIRCLE_RINGS);
            return Ok(Some(ResolvedProfileSelection::Regions(regions)));
        }
        if let Some(regions) = rings_from_sketch_circle_in_to_body(rings) {
            resolution
                .profile_work
                .record(ProfileNotes::BODY_CIRCLE_RINGS);
            return Ok(Some(ResolvedProfileSelection::Regions(regions)));
        }
        return Ok(Some(ResolvedProfileSelection::Loops(cyl_loops)));
    }
    let mut inserted_selections = Vec::new();
    let mut cap_selections = Vec::new();
    for face in inserted_faces {
        if has_prior_faces && any_off_plane_face && !face_has_off_plane_point(*face) {
            continue;
        }
        let points = face_points.complete_face_points(*face);
        let selection = match points.as_deref() {
            Some(points) => selection_containing_points(
                sketch,
                entities,
                points,
                tolerance,
                profile_work,
                resolution.ctx,
            )?,
            None => None,
        };
        if points.as_deref().is_some_and(|points| {
            points_share_sketch_offset(sketch, points.iter().copied(), tolerance)
        }) {
            cap_selections.push(selection.clone());
        }
        inserted_selections.push(selection);
    }
    let with_cyl_holes = |selection: ResolvedProfileSelection| {
        if let ResolvedProfileSelection::Loops(ref loops) = selection {
            if loops.len() == 1
                && !cyl_loops.is_empty()
                && !cyl_loops.contains(&loops[0])
                && usize::try_from(loops[0])
                    .ok()
                    .and_then(|idx| sketch.profiles.get(idx))
                    .is_some_and(|p| p.len() > 1)
            {
                if let Some(region) =
                    crate::design::geometry::loop_nesting::region_with_cylinder_loops(
                        sketch,
                        entities,
                        loops[0],
                        &cyl_loops,
                        tolerance,
                        profile_work,
                    )
                {
                    return ResolvedProfileSelection::Regions(vec![region]);
                }
            }
        }
        selection
    };
    if let Some(sel) = transition_inserted_profile_selection(
        sketch,
        entities,
        tolerance,
        inserted_selections,
        profile_work,
    ) {
        return Ok(Some(with_cyl_holes(sel)));
    }
    if !cap_selections.is_empty() && cap_selections.iter().all(Option::is_some) {
        if let Some(selection) = unique_resolved_selection(cap_selections) {
            return Ok(Some(with_cyl_holes(selection)));
        }
    }
    if let Some(selection) = unique_resolved_selection(cylindrical_selections) {
        return Ok(Some(selection));
    }
    if !cyl_loops.is_empty() {
        return Ok(Some(ResolvedProfileSelection::Loops(cyl_loops)));
    }
    let circles_of = |corners: Vec<FaceCorner>| {
        circles_bounding(sketch, entities, &corners, tolerance, profile_work)
            .map(ResolvedProfileSelection::Loops)
    };
    let mut near_sketch = face_corners(&face_points, inserted_faces);
    near_sketch.retain(|corner| {
        let height = corner
            .position
            .vector_from(*sk_origin)
            .dot(*sk_normal.as_raw());
        height.abs() <= tolerance * 10.0
    });
    if let Some(circles) = circles_of(near_sketch) {
        return Ok(Some(circles));
    }
    let immediate_previous_state_id = geometric!(state
        .transition
        .as_ref()
        .and_then(|transition| transition.previous_state_id));
    let (previous_history, previous) = geometric!(unique_history_state(
        resolution.histories,
        immediate_previous_state_id
    ));
    let previous_topology = geometric!(previous_history.topology(previous));
    let deleted = &geometric!(state.transition.as_ref()).topology.faces.deleted;
    let faces = geometric!(unique_multi_face_deleted_carrier_family(
        deleted,
        &previous_topology
    ));
    let prev_points = geometric!(state_indexes.get(previous_history, previous));
    let of_cylinder: Vec<_> = faces
        .iter()
        .map(|&face| {
            inserted_cylindrical_profile_selection(
                sketch,
                entities,
                &prev_points,
                face,
                tolerance,
                resolution.angular_tolerance,
            )
        })
        .collect();
    if let Some(circles) = ordered_unique_profile_selections(&of_cylinder) {
        return Ok(Some(circles));
    }
    let corners = face_corners(&prev_points, &faces);
    if points_share_sketch_offset(sketch, corners.iter().map(|c| c.position), tolerance) {
        if let Some(circles) = circles_of(corners) {
            return Ok(Some(circles));
        }
    }
    let mut selections = Vec::new();
    for face in faces {
        selections.push(match prev_points.complete_face_points(face) {
            Some(points) => selection_containing_points(
                sketch,
                entities,
                &points,
                tolerance,
                profile_work,
                resolution.ctx,
            )?,
            None => None,
        });
    }
    Ok(ordered_unique_profile_selections(&selections))
}

struct FaceCorner {
    position: Point3,
    /// The corner is the only one of a closed edge.
    closes: bool,
}

fn face_corners(points: &StateIndex, faces: &[i64]) -> Vec<FaceCorner> {
    let mut corners: Vec<FaceCorner> = Vec::new();
    let mut by_pos: Option<FastMap<[u64; 3], usize>> = None;
    let edge_vertices = points.edge_vertices();
    let key_of = |p: Point3| -> Option<[u64; 3]> {
        if p.x.is_nan() || p.y.is_nan() || p.z.is_nan() {
            return None;
        }
        let norm = |v: f64| if v == 0.0 { 0_u64 } else { v.to_bits() };
        Some([norm(p.x), norm(p.y), norm(p.z)])
    };
    for &face in faces {
        points.visit_edges(face, |edge| {
            let edge = edge.and_then(|edge| edge_vertices.at_most_one(edge).ok().flatten());
            for (vertex, other) in edge.into_iter().flat_map(|edge| {
                let ends = (edge.start_vertex, edge.end_vertex);
                [ends, (ends.1, ends.0)]
            }) {
                let Some(position) = points.sole_vertex_position(vertex) else {
                    continue;
                };
                let closes = vertex == other;
                if let Some(key) = key_of(position) {
                    if corners.len() > 8 || by_pos.is_some() {
                        let map = by_pos.get_or_insert_with(|| {
                            corners
                                .iter()
                                .enumerate()
                                .filter_map(|(idx, corner)| Some((key_of(corner.position)?, idx)))
                                .collect()
                        });
                        if let Some(&idx) = map.get(&key) {
                            corners[idx].closes |= closes;
                        } else {
                            let idx = corners.len();
                            corners.push(FaceCorner { position, closes });
                            map.insert(key, idx);
                        }
                        continue;
                    }
                }
                match corners.iter_mut().find(|c| c.position == position) {
                    Some(corner) => corner.closes |= closes,
                    None => corners.push(FaceCorner { position, closes }),
                }
            }
            Some(())
        });
    }
    corners
}

/// The loops of `sketch` that are one circle and bound the faces of `corners`:
/// two corners lie on the circle, or the only corner of a closed edge. Several
/// circles need every corner on one of them.
fn circles_bounding(
    sketch: &crate::design::sketches::Sketch,
    entities: &[SketchEntity],
    corners: &[FaceCorner],
    tolerance: f64,
    work: &ProfileGeometryWork,
) -> Option<Vec<u32>> {
    let mut projected: Vec<(Point2, bool)> = Vec::new();
    for corner in corners {
        let point = sketch.frame.project(corner.position);
        match projected
            .iter_mut()
            .find(|(existing, _)| (existing.u - point.u).hypot(existing.v - point.v) <= tolerance)
        {
            Some((_, closes)) => *closes |= corner.closes,
            None => projected.push((point, corner.closes)),
        }
    }
    let mut on_circles = vec![false; projected.len()];
    let mut circles = Vec::new();
    for (index, profile) in (0..).zip(&sketch.profiles) {
        let [use_] = profile.as_slice() else {
            continue;
        };
        let Some(circle) = work.find_entity(entities, &use_.entity).filter(|entity| {
            matches!(
                entity.geometry,
                SketchGeometry::Curve(PlanarCurve::Circle { .. })
            )
        }) else {
            continue;
        };
        let on: Vec<bool> = projected
            .iter()
            .map(|(point, _)| point_on_sketch_curve(*point, &circle.geometry, tolerance))
            .collect();
        let held = || projected.iter().zip(&on).filter(|(_, on)| **on);
        if held().count() >= 2 || held().any(|((_, closes), _)| *closes) {
            circles.push(index);
            on_circles
                .iter_mut()
                .zip(on)
                .for_each(|(any, on)| *any |= on);
        }
    }
    (circles.len() == 1 || !circles.is_empty() && on_circles.into_iter().all(|on| on))
        .then_some(circles)
}

fn linked_transition_state(
    histories: &[cadmpeg_f3d_native::history_records::AsmHistory],
    state_id: i64,
    previous_state_id: i64,
) -> Option<(
    &cadmpeg_f3d_native::history_records::AsmHistory,
    &cadmpeg_f3d_native::history_records::AsmDeltaState,
)> {
    let found = unique_history_state(histories, state_id)?;
    let chain = state_chain_back(found.0, found.1, previous_state_id, ChainLimit::EmptyOnly)?;
    chain
        .iter()
        .skip(1)
        .all(|(state, _)| unique_history_state(histories, state.state_id).is_some())
        .then_some(found)
}

fn topology_delta_keeps_entities(
    delta: &cadmpeg_f3d_native::history_records::AsmHistoricalTopologyDelta,
) -> bool {
    [
        &delta.bodies,
        &delta.regions,
        &delta.shells,
        &delta.faces,
        &delta.loops,
        &delta.coedges,
        &delta.edges,
        &delta.vertices,
        &delta.points,
        &delta.surfaces,
        &delta.curves,
        &delta.pcurves,
    ]
    .into_iter()
    .all(|family| family.inserted.is_empty() && family.deleted.is_empty())
}

fn points_share_sketch_offset(
    sketch: &crate::design::sketches::Sketch,
    points: impl IntoIterator<Item = Point3>,
    tolerance: f64,
) -> bool {
    let crate::design::sketches::SketchFrame { origin, normal, .. } = sketch.frame;
    let mut offsets = points
        .into_iter()
        .map(|point| point.vector_from(*origin).dot(*normal.as_raw()));
    let Some(first) = offsets.next() else {
        return false;
    };
    offsets.all(|offset| (offset - first).abs() <= tolerance)
}

fn concentric_circles_between(
    circles: &[(u32, f64)],
    inner: f64,
    outer: f64,
    min_count: usize,
    tolerance: f64,
) -> Option<Vec<u32>> {
    let mut chosen: Vec<(u32, f64)> = circles
        .iter()
        .copied()
        .filter(|(_, radius)| *radius > inner + tolerance && *radius <= outer + tolerance)
        .collect();
    if chosen.len() < min_count
        || !chosen
            .iter()
            .any(|(_, radius)| (radius - outer).abs() <= tolerance)
    {
        return None;
    }
    chosen.sort_by(|left, right| left.1.total_cmp(&right.1).then(left.0.cmp(&right.0)));
    Some(chosen.into_iter().map(|(index, _)| index).collect())
}

pub(super) fn circle_indices_outside_body(
    circles: &[(u32, f64)],
    inner: f64,
    outer: f64,
    tolerance: f64,
) -> Option<Vec<u32>> {
    concentric_circles_between(circles, inner, outer, 2, tolerance)
}

pub(super) fn circle_indices_inward_shoulder(
    circles: &[(u32, f64)],
    inner: f64,
    body: f64,
    wall: f64,
    tolerance: f64,
) -> Option<Vec<u32>> {
    if body <= inner + tolerance || wall <= body + tolerance {
        return None;
    }
    let mut outside: Option<(u32, f64)> = None;
    for &(index, radius) in circles {
        if radius > body + tolerance && outside.is_none_or(|(_, have)| radius < have) {
            outside = Some((index, radius));
        }
    }
    let (_, outer_radius) = outside?;
    if outer_radius > wall + tolerance {
        return None;
    }
    concentric_circles_between(circles, inner, outer_radius, 1, tolerance)
}

pub(super) struct ConcentricCircle<'a> {
    pub(super) index: u32,
    pub(super) center: Point2,
    pub(super) radius: f64,
    pub(super) use_: &'a crate::design::sketches::SketchEntityUse,
}

#[derive(Clone, Copy)]
struct BodyCircleRings<'a> {
    sketch: &'a crate::design::sketches::Sketch,
    entities: &'a [crate::design::sketches::SketchEntity],
    face_points: &'a StateIndex,
    previous: Option<&'a cadmpeg_f3d_native::history_records::AsmHistoricalTopology>,
    inserted_faces: &'a [i64],
    cyl_loops: &'a [u32],
    tolerance: f64,
    angular_tolerance: f64,
}

fn sketch_circle_profiles<'a>(
    sketch: &'a crate::design::sketches::Sketch,
    entities: &[crate::design::sketches::SketchEntity],
) -> Vec<ConcentricCircle<'a>> {
    let mut circles = Vec::new();
    for (index, profile) in sketch.profiles.iter().enumerate() {
        let [use_] = profile.as_slice() else {
            continue;
        };
        let Some(entity) = entities.iter().find(|entity| {
            entity.sketch == sketch.id && entity.id() == &use_.entity && !entity.construction
        }) else {
            continue;
        };
        let SketchGeometry::Curve(PlanarCurve::Circle { center, radius }) = entity.geometry else {
            continue;
        };
        let Ok(index) = u32::try_from(index) else {
            continue;
        };
        circles.push(ConcentricCircle {
            index,
            center: *center,
            radius: radius.get(),
            use_,
        });
    }
    circles
}

fn agreed_face_radii(
    rings: BodyCircleRings<'_>,
    circles: &[ConcentricCircle<'_>],
    accepts: impl Fn(&ConcentricCircle<'_>, f64, f64) -> bool,
) -> Option<(f64, f64, u32)> {
    let BodyCircleRings {
        sketch,
        face_points,
        inserted_faces,
        cyl_loops,
        tolerance,
        angular_tolerance,
        ..
    } = rings;
    let normal = *sketch.frame.normal.as_raw();
    let mut agreed: Option<(f64, f64, u32)> = None;
    let face_surfaces = face_points.face_surfaces();
    let surface_planes = face_points.surface_planes();
    for face in inserted_faces {
        let Ok(Some(binding)) = face_surfaces.at_most_one(*face) else {
            return None;
        };
        let carrier = binding.carrier;
        let plane = match surface_planes.at_most_one(carrier) {
            Ok(Some(plane)) => plane,
            Ok(None) => continue,
            Err(_) => return None,
        };
        if !axes_parallel(plane.normal, normal, angular_tolerance) {
            continue;
        }
        let mut projected = Vec::new();
        for point in face_points.stated_face_points(*face) {
            projected.push(sketch.frame.project(point));
        }
        if projected.is_empty() {
            return None;
        }
        let mut found = None;
        for circle in circles
            .iter()
            .filter(|circle| cyl_loops.contains(&circle.index))
        {
            let mut radii = Vec::new();
            for point in &projected {
                let radius = (point.u - circle.center.u).hypot(point.v - circle.center.v);
                if !radii
                    .iter()
                    .any(|have: &f64| (have - radius).abs() <= tolerance)
                {
                    radii.push(radius);
                }
            }
            if radii.len() != 2 {
                continue;
            }
            radii.sort_by(f64::total_cmp);
            let (inner, outer) = (radii[0], radii[1]);
            if !accepts(circle, inner, outer) {
                continue;
            }
            if found.replace((inner, outer, circle.index)).is_some() {
                return None;
            }
        }
        let found = found?;
        if let Some((inner, outer, profile)) = agreed {
            if (inner - found.0).abs() > tolerance
                || (outer - found.1).abs() > tolerance
                || profile != found.2
            {
                return None;
            }
        } else {
            agreed = Some(found);
        }
    }
    agreed
}

fn cylinder_centered_at(
    sketch: &crate::design::sketches::Sketch,
    center: Point2,
    cylinder: &cadmpeg_f3d_native::history_records::AsmHistoricalCylinder,
    tolerance: f64,
    angular_tolerance: f64,
) -> bool {
    axes_parallel(
        cylinder.axis,
        *sketch.frame.normal.as_raw(),
        angular_tolerance,
    ) && cylinder.radius.is_finite()
        && {
            let point = sketch.frame.project(cylinder.origin);
            (point.u - center.u).hypot(point.v - center.v) <= tolerance
        }
}

fn rings_from_body_to_sketch_circle(
    rings: BodyCircleRings<'_>,
) -> Option<Vec<crate::design::profiles::SketchProfileRegion>> {
    let BodyCircleRings {
        sketch,
        entities,
        previous,
        tolerance,
        angular_tolerance,
        ..
    } = rings;
    let previous = previous?;
    let circles = sketch_circle_profiles(sketch, entities);
    let (inner, outer, outer_profile) = agreed_face_radii(rings, &circles, |circle, _, outer| {
        (outer - circle.radius).abs() <= tolerance
    })?;
    let outer_circle = circles
        .iter()
        .find(|circle| circle.index == outer_profile)?;
    let same_center = |circle: &ConcentricCircle<'_>| {
        (circle.center.u - outer_circle.center.u).hypot(circle.center.v - outer_circle.center.v)
            <= tolerance
    };
    let body = previous.surface_cylinders.iter().any(|cylinder| {
        cylinder_centered_at(
            sketch,
            outer_circle.center,
            cylinder,
            tolerance,
            angular_tolerance,
        ) && (cylinder.radius - inner).abs() <= tolerance
    });
    if !body {
        return None;
    }
    let concentric: Vec<(u32, f64)> = circles
        .iter()
        .filter(|circle| same_center(circle))
        .map(|circle| (circle.index, circle.radius))
        .collect();
    let indices = circle_indices_outside_body(&concentric, inner, outer, tolerance)?;
    let innermost_hole = circles
        .iter()
        .find(|circle| same_center(circle) && (circle.radius - inner).abs() <= tolerance);
    concentric_ring_regions(&circles, &indices, innermost_hole)
}

fn rings_from_sketch_circle_in_to_body(
    rings: BodyCircleRings<'_>,
) -> Option<Vec<crate::design::profiles::SketchProfileRegion>> {
    let BodyCircleRings {
        sketch,
        entities,
        previous,
        tolerance,
        angular_tolerance,
        ..
    } = rings;
    let previous = previous?;
    let circles = sketch_circle_profiles(sketch, entities);
    let (inner, body, inner_profile) =
        agreed_face_radii(rings, &circles, |circle, inner, outer| {
            (inner - circle.radius).abs() <= tolerance && outer > inner + tolerance
        })?;
    let inner_circle = circles
        .iter()
        .find(|circle| circle.index == inner_profile)?;
    let same_center = |circle: &ConcentricCircle<'_>| {
        (circle.center.u - inner_circle.center.u).hypot(circle.center.v - inner_circle.center.v)
            <= tolerance
    };
    let centered = |cylinder: &cadmpeg_f3d_native::history_records::AsmHistoricalCylinder| {
        cylinder_centered_at(
            sketch,
            inner_circle.center,
            cylinder,
            tolerance,
            angular_tolerance,
        )
    };
    if !previous
        .surface_cylinders
        .iter()
        .any(|cylinder| centered(cylinder) && (cylinder.radius - body).abs() <= tolerance)
    {
        return None;
    }
    let mut wall = None;
    for cylinder in &previous.surface_cylinders {
        if !centered(cylinder) || cylinder.radius <= body + tolerance {
            continue;
        }
        wall = Some(match wall {
            Some(have) if have < cylinder.radius => have,
            _ => cylinder.radius,
        });
    }
    let wall = wall?;
    let concentric: Vec<(u32, f64)> = circles
        .iter()
        .filter(|circle| same_center(circle))
        .map(|circle| (circle.index, circle.radius))
        .collect();
    let indices = circle_indices_inward_shoulder(&concentric, inner, body, wall, tolerance)?;
    concentric_ring_regions(&circles, &indices, Some(inner_circle))
}

pub(super) fn concentric_ring_regions(
    circles: &[ConcentricCircle<'_>],
    indices: &[u32],
    innermost_hole: Option<&ConcentricCircle<'_>>,
) -> Option<Vec<crate::design::profiles::SketchProfileRegion>> {
    use crate::design::profiles::{SketchProfileBoundaryUse, SketchProfileRegion};
    use cadmpeg_ir::scalar::DirectedParameterRange;

    let circle_use = |circle: &ConcentricCircle<'_>, reversed: bool| {
        Some(SketchProfileBoundaryUse {
            entity: circle.use_.entity.clone(),
            parameter_range: DirectedParameterRange::new([0.0, std::f64::consts::TAU]).ok()?,
            reversed,
        })
    };
    let mut regions = Vec::with_capacity(indices.len());
    let mut previous = innermost_hole;
    for &index in indices {
        let circle = circles.iter().find(|circle| circle.index == index)?;
        let outer = vec![circle_use(circle, circle.use_.reversed)?];
        let holes = match previous {
            Some(hole) => vec![vec![circle_use(hole, !hole.use_.reversed)?]],
            None => Vec::new(),
        };
        regions.push(SketchProfileRegion::trimmed(outer, holes).ok()?);
        previous = Some(circle);
    }
    Some(regions)
}

fn inserted_cylindrical_profile_selection(
    sketch: &crate::design::sketches::Sketch,
    entities: &[crate::design::sketches::SketchEntity],
    face_points: &StateIndex,
    face: i64,
    linear_tolerance: f64,
    angular_tolerance: f64,
) -> Option<ResolvedProfileSelection> {
    let carrier = face_points
        .face_surfaces()
        .sole(face)
        .map(|binding| binding.carrier)?;
    let cylinder = face_points.surface_cylinders().sole(carrier)?;
    if !cylinder.radius.is_finite() || cylinder.radius <= 0.0 {
        return None;
    }
    let crate::design::sketches::SketchFrame {
        origin: sketch_origin,
        normal: sketch_normal,
        ..
    } = sketch.frame;
    let alignment = cylinder.axis.x * sketch_normal.x
        + cylinder.axis.y * sketch_normal.y
        + cylinder.axis.z * sketch_normal.z;
    if !axes_parallel(cylinder.axis, *sketch_normal.as_raw(), angular_tolerance) || alignment == 0.0
    {
        return None;
    }
    let offset = (sketch_origin.x - cylinder.origin.x) * sketch_normal.x
        + (sketch_origin.y - cylinder.origin.y) * sketch_normal.y
        + (sketch_origin.z - cylinder.origin.z) * sketch_normal.z;
    let parameter = offset / alignment;
    let center = sketch.frame.project(Point3::new(
        cylinder.origin.x + parameter * cylinder.axis.x,
        cylinder.origin.y + parameter * cylinder.axis.y,
        cylinder.origin.z + parameter * cylinder.axis.z,
    ));
    let points = face_points.complete_face_points(face)?;
    let mut projected = Vec::new();
    for point in &points {
        let point = sketch.frame.project(*point);
        projected.push(point);
    }
    let mut matches = sketch
        .profiles
        .iter()
        .enumerate()
        .filter_map(|(index, profile)| {
            let [use_] = profile.as_slice() else {
                return None;
            };
            let entity = entities
                .iter()
                .find(|entity| entity.sketch == sketch.id && entity.id() == &use_.entity)?;
            let SketchGeometry::Curve(PlanarCurve::Circle {
                center: candidate_center,
                radius: candidate_radius,
            }) = entity.geometry
            else {
                return None;
            };
            (same_circle(
                (center, cylinder.radius),
                (candidate_center.get(), candidate_radius.get()),
                linear_tolerance,
            ) && projected.iter().all(|point| {
                ((point.u - candidate_center.u).hypot(point.v - candidate_center.v)
                    - candidate_radius.get())
                .abs()
                    <= linear_tolerance
            }))
            .then(|| u32::try_from(index).ok())?
        });
    let profile = matches.next()?;
    matches
        .next()
        .is_none()
        .then(|| ResolvedProfileSelection::Loops(vec![profile]))
}

fn spatial_group_profiles(
    groups: &[&DesignExtrudeSelectionGroup],
    members: &[DesignExtrudeSelectionMember],
    sketch: &crate::design::sketches::SpatialSketch,
    curve_identities: &[SketchCurveIdentity],
    resolution: ScopedExtrudeProfileResolution<'_>,
    history_state_id: Option<i64>,
    previous_history_state_id: Option<i64>,
) -> Result<Option<Vec<u32>>, CodecError> {
    let mut indices = Vec::new();
    for group in groups {
        let Some(index) = resolved_spatial_extrude_profile_selection(
            group,
            members,
            sketch,
            curve_identities,
            resolution,
            history_state_id,
            previous_history_state_id,
        )?
        else {
            return Ok(None);
        };
        if !indices.contains(&index) {
            indices.push(index);
        }
    }
    Ok(Some(indices))
}

fn resolved_spatial_extrude_profile_selection(
    group: &DesignExtrudeSelectionGroup,
    members: &[DesignExtrudeSelectionMember],
    sketch: &crate::design::sketches::SpatialSketch,
    curve_identities: &[SketchCurveIdentity],
    resolution: ScopedExtrudeProfileResolution<'_>,
    history_state_id: Option<i64>,
    previous_history_state_id: Option<i64>,
) -> Result<Option<u32>, CodecError> {
    let named: Vec<_> = member_run(group, members)
        .unwrap_or_default()
        .into_iter()
        .map(|member| {
            let (primary, secondary) = picked_curve(member)?;
            let curve =
                cadmpeg_f3d_native::ids::neutral_sketch_curve_id(&sketch.id, primary, secondary);
            sole_loop(loops_using(&sketch.profiles, &curve))
        })
        .collect();
    if let Some(profile) = named.iter().copied().flatten().next() {
        if named.iter().flatten().any(|other| *other != profile) {
            return Ok(None);
        }
        if named.iter().all(Option::is_some) {
            return Ok(Some(profile));
        }
    }
    let transition = if let Some((state_id, previous_state_id)) =
        history_state_id.zip(previous_history_state_id)
    {
        transition_spatial_profile_selection(
            sketch,
            resolution.spatial_entities,
            resolution.histories,
            state_id,
            previous_state_id,
            resolution.linear_tolerance,
        )?
    } else {
        None
    };
    let unprofiled = |curve: &SketchCurveIdentity| {
        resolution.spatial_entities.iter().any(|entity| {
            entity.sketch == sketch.id
                && entity.native_ref.as_deref() == Some(curve.id.as_str())
                && loops_using(&sketch.profiles, entity.id()).next().is_none()
        })
    };
    let names_unprofiled = |member: &DesignExtrudeSelectionMember| {
        curve_identities.iter().any(|curve| {
            (curve.primary_id.get() == member.local_id
                || curve.secondary_id != 0 && curve.secondary_id == member.local_id)
                && unprofiled(curve)
        })
    };
    Ok(transition.or_else(|| {
        (sketch.profiles.len() == 1
            && !members.iter().any(|member| {
                native_stream(&member.id) == native_stream(&group.id)
                    && member.group_record_index == group.record_index
                    && names_unprofiled(member)
            }))
        .then_some(0)
    }))
}

fn transition_spatial_profile_selection(
    sketch: &crate::design::sketches::SpatialSketch,
    entities: &[crate::design::sketches::SpatialSketchEntity],
    histories: &[cadmpeg_f3d_native::history_records::AsmHistory],
    state_id: i64,
    previous_state_id: i64,
    linear_tolerance: f64,
) -> Result<Option<u32>, CodecError> {
    let Some((history, state)) = linked_transition_state(histories, state_id, previous_state_id)
    else {
        return Ok(None);
    };
    let Some(topology) = history.topology(state) else {
        return Ok(None);
    };
    let tolerance = linear_tolerance;
    let unique = |faces: &[i64],
                  topology: &Arc<cadmpeg_f3d_native::history_records::AsmHistoricalTopology>|
     -> Result<Option<u32>, CodecError> {
        let face_points = StateIndex::new(Arc::clone(topology));
        let mut indices = Vec::new();
        for face in faces {
            if let Some(points) = face_points.complete_face_points(*face) {
                if let Some(index) =
                    spatial_polyline_profile_containing_points(sketch, entities, &points, tolerance)
                {
                    indices.push(index);
                }
            }
        }
        indices.sort_unstable_by(Ord::cmp);
        indices.dedup();
        Ok((indices.len() == 1).then(|| indices[0]))
    };
    let Some(transition) = state.transition.as_ref() else {
        return Ok(None);
    };
    if let Some(index) = unique(&transition.topology.faces.inserted, &topology)? {
        return Ok(Some(index));
    }
    let Some(immediate_previous_state_id) = transition.previous_state_id else {
        return Ok(None);
    };
    let Some((previous_history, previous)) =
        unique_history_state(histories, immediate_previous_state_id)
    else {
        return Ok(None);
    };
    let Some(previous_topology) = previous_history.topology(previous) else {
        return Ok(None);
    };
    unique(&transition.topology.faces.deleted, &previous_topology)
}

fn outside_elliptical_profile(
    sketch: &crate::design::sketches::SpatialSketch,
    profile: &crate::design::sketches::SpatialSketchProfile,
    entities: &[crate::design::sketches::SpatialSketchEntity],
    points: &[Point3],
    tolerance: f64,
) -> bool {
    let u_axis = Vector3::from(profile.u_axis);
    let axes = [u_axis, Vector3::from(profile.normal).cross(u_axis)];
    let project =
        |point: Point3| axes.map(|axis| point.vector_from(profile.origin.get()).dot(axis));
    let mut boxes = Vec::new();
    if let Some(capacity) = profile.boundary.len().checked_mul(2_usize) {
        boxes.reserve(capacity);
    }
    let mut elliptical = false;
    for use_ in &profile.boundary {
        let Some(entity) = entities
            .iter()
            .find(|entity| entity.sketch == sketch.id && entity.id() == &use_.entity)
        else {
            return false;
        };
        let middles = match &entity.geometry {
            SpatialSketchGeometry::Line { start, end } => {
                [start, end].map(|end| (project(end.get()), [0.0; 2]))
            }
            SpatialSketchGeometry::Ellipse {
                center,
                normal,
                reference_direction,
                radii,
                ..
            } => {
                elliptical = true;
                let major = *reference_direction.as_raw();
                let minor = normal.as_raw().cross(major);
                let half = axes.map(|axis| {
                    (radii.major().get() * major.dot(axis))
                        .hypot(radii.minor().get() * minor.dot(axis))
                });
                [(project(center.get()), half); 2]
            }
            _ => return false,
        };
        boxes.extend(middles.map(|([u, v], [along_u, along_v])| {
            [
                Point2::new(u - along_u, v - along_v),
                Point2::new(u + along_u, v + along_v),
            ]
        }));
    }
    elliptical
        && merged_bounds(boxes).is_some_and(|bounds| {
            points
                .iter()
                .any(|point| !point_in_box(project(*point).into(), bounds, tolerance))
        })
}

fn spatial_polyline_profile_containing_points(
    sketch: &crate::design::sketches::SpatialSketch,
    entities: &[crate::design::sketches::SpatialSketchEntity],
    points: &[Point3],
    tolerance: f64,
) -> Option<u32> {
    let mut selected = None;
    for (index, profile) in sketch.profiles.iter().enumerate() {
        let mut offsets = points.iter().map(|point| {
            point
                .vector_from(profile.origin.get())
                .dot(profile.normal.into())
        });
        let Some(first) = offsets.next() else {
            continue;
        };
        if !offsets.all(|offset| (offset - first).abs() <= tolerance) {
            continue;
        }
        let normal = Vector3::from(profile.normal);
        let u_axis = Vector3::from(profile.u_axis);
        let v_axis = normal.cross(u_axis);
        let project = |point: Point3| {
            let offset = point.vector_from(profile.origin.get());
            Point2::new(offset.dot(u_axis), offset.dot(v_axis))
        };
        if outside_elliptical_profile(sketch, profile, entities, points, tolerance) {
            continue;
        }
        let mut polygon = Vec::new();
        for use_ in &profile.boundary {
            let entity = entities
                .iter()
                .find(|entity| entity.sketch == sketch.id && entity.id() == &use_.entity)?;
            let SpatialSketchGeometry::Line { start, end } = &entity.geometry else {
                return None;
            };
            let point = project(if use_.reversed {
                end.get()
            } else {
                start.get()
            });
            polygon.push(point);
        }
        if polygon.len() >= 3
            && points.iter().all(|point| {
                let point = project(*point);
                encloses(polygon.iter().copied(), point)
                    || polygon
                        .iter()
                        .zip(polygon.iter().cycle().skip(1))
                        .any(|(start, end)| {
                            point_chord_distance(point, (*start, *end)) <= tolerance
                        })
            })
        {
            let Ok(index) = u32::try_from(index) else {
                return None;
            };
            if selected.replace(index).is_some() {
                return None;
            }
        }
    }
    selected
}

fn unique_multi_face_deleted_carrier_family(
    deleted_faces: &[i64],
    topology: &cadmpeg_f3d_native::history_records::AsmHistoricalTopology,
) -> Option<Vec<i64>> {
    let mut seen = FastSet::default();
    let mut families = FastMap::<i64, Vec<i64>>::default();
    for face in deleted_faces.iter().copied() {
        if seen.contains(&face) {
            return None;
        }
        seen.insert(face);
        let mut bindings = topology
            .face_surfaces
            .iter()
            .filter(|binding| binding.entity == face);
        let carrier = bindings.next().map(|binding| binding.carrier)?;
        if bindings.next().is_some() {
            return None;
        }
        families.entry(carrier).or_default().push(face);
    }
    let mut candidates = families.into_values().filter(|faces| faces.len() > 1);
    let mut faces = candidates.next()?;
    if candidates.next().is_some() {
        return None;
    }
    faces.sort_unstable_by(Ord::cmp);
    Some(faces)
}

fn unique_resolved_selection<T: PartialEq>(
    selections: impl IntoIterator<Item = Option<T>>,
) -> Option<T> {
    let mut selections = selections.into_iter().flatten();
    let first = selections.next()?;
    selections
        .all(|selection| selection == first)
        .then_some(first)
}

pub(in crate::design) fn transition_inserted_profile_selection(
    sketch: &crate::design::sketches::Sketch,
    entities: &[crate::design::sketches::SketchEntity],
    tolerance: f64,
    selections: Vec<Option<ResolvedProfileSelection>>,
    profile_work: &ProfileGeometryWork,
) -> Option<ResolvedProfileSelection> {
    use crate::design::profiles::SketchProfileRegion;

    let first_selection = selections.iter().flatten().next();
    if let Some(first) = first_selection {
        if selections
            .iter()
            .flatten()
            .all(|selection| selection == first)
        {
            return selections.into_iter().flatten().next();
        }
    }
    let single_holed_region = {
        let mut regions = selections
            .iter()
            .flatten()
            .filter_map(|selection| match selection {
                ResolvedProfileSelection::Regions(regions) => match regions.as_slice() {
                    [SketchProfileRegion::Loops { loops }] if !loops.holes().is_empty() => {
                        Some((loops.outer(), loops.holes()))
                    }
                    _ => None,
                },
                ResolvedProfileSelection::Loops(_) => None,
            });
        regions
            .next()
            .filter(|&first_reg| regions.all(|candidate| candidate == first_reg))
    };
    let mut loop_selections = selections
        .iter()
        .flatten()
        .filter_map(|selection| match selection {
            ResolvedProfileSelection::Loops(loops) if !loops.is_empty() => Some(loops.as_slice()),
            _ => None,
        });
    if let Some(first) = loop_selections.next() {
        let defer_to_holed_region = single_holed_region.is_some_and(|(outer, holes)| {
            selections
                .iter()
                .flatten()
                .all(|selection| match selection {
                    ResolvedProfileSelection::Regions(regions) => matches!(
                        regions.as_slice(),
                        [SketchProfileRegion::Loops { loops }]
                            if loops.outer() == outer && loops.holes() == holes
                    ),
                    ResolvedProfileSelection::Loops(loops) => {
                        !loops.is_empty()
                            && loops
                                .iter()
                                .all(|profile| *profile == outer || holes.contains(profile))
                    }
                })
        });
        if !defer_to_holed_region && loop_selections.all(|candidate| candidate == first) {
            return selections.into_iter().flatten().find(|selection| {
                matches!(selection, ResolvedProfileSelection::Loops(loops) if !loops.is_empty())
            });
        }
    }
    if selections.iter().flatten().all(|selection| {
        matches!(selection, ResolvedProfileSelection::Loops(loops) if !loops.is_empty())
    }) {
        let mut loops = Vec::new();
        let mut stated: HashMap<u32, Option<()>> = HashMap::new();
        for selection in selections.iter().flatten() {
            let ResolvedProfileSelection::Loops(selected) = selection else { continue; };
            for profile in selected.iter().copied() {
                cadmpeg_core::decode::insert_unique(&mut stated, profile, ());
                if !loops.contains(&profile) {
                    loops.push(profile);
                }
            }
        }
        if !loops.is_empty() {
            if profile_loops_are_independent(
                sketch,
                entities,
                &loops,
                tolerance,
                profile_work,
            ) {
                return Some(ResolvedProfileSelection::Loops(loops));
            }
            let multi_face_loops: Vec<u32> = loops
                .iter()
                .copied()
                .filter(|p| stated.get(p) == Some(&None))
                .collect();
            if !multi_face_loops.is_empty()
                && multi_face_loops.len() < loops.len()
                && profile_loops_are_independent(
                    sketch,
                    entities,
                    &multi_face_loops,
                    tolerance,
                    profile_work,
                )
            {
                return Some(ResolvedProfileSelection::Loops(multi_face_loops));
            }
            if loops.len() == sketch.profiles.len() {
                loops.sort_unstable();
                return Some(ResolvedProfileSelection::Loops(loops));
            }
        }
    }
    let mut regions = selections
        .iter()
        .flatten()
        .filter_map(|selection| match selection {
            ResolvedProfileSelection::Regions(regions) => match regions.as_slice() {
                [SketchProfileRegion::Loops { loops }] if !loops.holes().is_empty() => {
                    Some((loops.outer(), loops.holes()))
                }
                _ => None,
            },
            ResolvedProfileSelection::Loops(_) => None,
        });
    let (outer, holes) = regions.next()?;
    if regions.any(|candidate| candidate != (outer, holes)) {
        return None;
    }
    let mut has_outer_support = false;
    let mut supported_holes = Vec::new();
    for selection in selections.iter().flatten() {
        match selection {
            ResolvedProfileSelection::Regions(regions)
                if matches!(
                    regions.as_slice(),
                    [SketchProfileRegion::Loops { loops }] if loops.outer() == outer && loops.holes() == holes
                ) => {}
            ResolvedProfileSelection::Loops(loops)
                if !loops.is_empty()
                    && loops
                        .iter()
                        .all(|profile| *profile == outer || holes.contains(profile)) =>
            {
                for &profile in loops {
                    if profile == outer {
                        has_outer_support = true;
                    } else if holes.contains(&profile) && !supported_holes.contains(&profile) {
                        supported_holes.push(profile);
                    }
                }
            }
            _ => return None,
        }
    }
    if !has_outer_support {
        if !supported_holes.is_empty() {
            profile_work.record(ProfileNotes::HOLE_BOUNDARY_INFERRED);
            return Some(ResolvedProfileSelection::Loops(supported_holes));
        }
        return None;
    }
    let region = SketchProfileRegion::loops(outer, holes.to_vec()).ok()?;
    profile_work.record(ProfileNotes::REGION_HOLE_INFERRED);
    Some(ResolvedProfileSelection::Regions(vec![region]))
}

fn historical_selection_regions(
    members: &[&DesignExtrudeSelectionMember],
    sketch: &crate::design::sketches::Sketch,
    entities: &[crate::design::sketches::SketchEntity],
    histories: &[cadmpeg_f3d_native::history_records::AsmHistory],
    linear_tolerance: f64,
    profile_work: &ProfileGeometryWork,
    ctx: &DecodeContext<'_>,
) -> Result<Option<ResolvedProfileSelection>, CodecError> {
    let tolerance = linear_tolerance;
    let states = cadmpeg_core::decode::unique_index(histories.iter().flat_map(|history| {
        history
            .states()
            .iter()
            .map(move |state| (state.state_id, (history, state)))
    }));
    let Some(first_member) = members.first() else {
        return Ok(None);
    };
    let mut state_ids = Vec::new();
    if let Some(binding) = first_member.historical.as_ref() {
        for state_id in binding.state_ids.iter().copied() {
            if !state_ids.contains(&state_id) {
                state_ids.push(state_id);
            }
        }
    }
    for member in &members[1..] {
        state_ids.retain(|state_id| {
            member
                .historical
                .as_ref()
                .is_some_and(|binding| binding.state_ids.contains(state_id))
        });
    }
    state_ids.sort_unstable_by(Ord::cmp);
    let mut previous_member_points: Option<Vec<Vec<Point3>>> = None;
    let mut state_selection = None;
    let mut conflicting_state_selections = false;
    for state_id in state_ids {
        let Some(topology) = states
            .get(&state_id)
            .and_then(|state| state.as_ref())
            .and_then(|(history, state)| history.topology(state))
        else {
            continue;
        };
        let positions = EntityPositions::new(&topology);
        let mut member_points = Vec::new();
        let mut complete = true;
        for member in members {
            let points = positions.of_member(member).or_else(|| {
                resolved_selection_member_point(member, sketch, entities).map(|point| vec![point])
            });
            let Some(points) = points else {
                complete = false;
                break;
            };
            member_points.push(points);
        }
        if !complete {
            continue;
        }
        if previous_member_points
            .as_ref()
            .is_some_and(|previous| same_member_point_bits(previous, &member_points))
        {
            continue;
        }
        let selection = selection_for_member_points(
            members,
            sketch,
            entities,
            &member_points,
            tolerance,
            profile_work,
            ctx,
        )?;
        previous_member_points = Some(member_points);
        if let Some(selection) = selection {
            if let Some(previous) = state_selection.as_ref() {
                conflicting_state_selections |= previous != &selection;
            } else {
                state_selection = Some(selection);
            }
        }
    }
    if state_selection.is_some() {
        return Ok(if conflicting_state_selections {
            None
        } else {
            state_selection
        });
    }
    let mut member_points = Vec::new();
    let mut complete = true;
    for member in members {
        let Some(point) = resolved_selection_member_point(member, sketch, entities) else {
            complete = false;
            break;
        };
        let points = vec![point];
        member_points.push(points);
    }
    if complete {
        if let Some(selection) = selection_for_member_points(
            members,
            sketch,
            entities,
            &member_points,
            tolerance,
            profile_work,
            ctx,
        )? {
            return Ok(Some(selection));
        }
    }
    let mut selections = Vec::new();
    for member in members {
        let selection =
            if let Some(point) = resolved_selection_member_point(member, sketch, entities) {
                selection_containing_points(
                    sketch,
                    entities,
                    std::slice::from_ref(&point),
                    tolerance,
                    profile_work,
                    ctx,
                )?
            } else {
                resolved_selection_member_profiles(member, sketch)
                    .filter(|profiles| profiles.len() == 1)
                    .map(ResolvedProfileSelection::Loops)
            };
        selections.push(selection);
    }
    Ok(combine_member_selections(members, sketch, &selections))
}

fn combine_member_selections(
    members: &[&DesignExtrudeSelectionMember],
    sketch: &crate::design::sketches::Sketch,
    selections: &[Option<ResolvedProfileSelection>],
) -> Option<ResolvedProfileSelection> {
    if let Some(joined) = ordered_unique_profile_selections(selections) {
        return Some(joined);
    }
    region_with_boundary_selection_members(members, sketch, selections)
}

fn same_member_point_bits(left: &[Vec<Point3>], right: &[Vec<Point3>]) -> bool {
    left.len() == right.len()
        && left.iter().zip(right).all(|(left, right)| {
            left.len() == right.len()
                && left.iter().zip(right).all(|(left, right)| {
                    left.x.to_bits() == right.x.to_bits()
                        && left.y.to_bits() == right.y.to_bits()
                        && left.z.to_bits() == right.z.to_bits()
                })
        })
}

fn selection_for_member_points(
    members: &[&DesignExtrudeSelectionMember],
    sketch: &crate::design::sketches::Sketch,
    entities: &[crate::design::sketches::SketchEntity],
    member_points: &[Vec<Point3>],
    tolerance: f64,
    profile_work: &ProfileGeometryWork,
    ctx: &DecodeContext<'_>,
) -> Result<Option<ResolvedProfileSelection>, CodecError> {
    let mut all_points = Vec::new();
    for point in member_points.iter().flatten().copied() {
        all_points.push(point);
    }
    if let Some(selection) =
        selection_containing_points(sketch, entities, &all_points, tolerance, profile_work, ctx)?
    {
        return Ok(Some(selection));
    }
    let mut selections = Vec::new();
    for points in member_points {
        let selection =
            selection_containing_points(sketch, entities, points, tolerance, profile_work, ctx)?;
        selections.push(selection);
    }
    Ok(combine_member_selections(members, sketch, &selections))
}

fn region_with_boundary_selection_members(
    members: &[&DesignExtrudeSelectionMember],
    sketch: &crate::design::sketches::Sketch,
    selections: &[Option<ResolvedProfileSelection>],
) -> Option<ResolvedProfileSelection> {
    use crate::design::profiles::SketchProfileRegion;

    let mut regions = selections.iter().filter_map(|selection| match selection {
        Some(ResolvedProfileSelection::Regions(regions)) => Some(regions.as_slice()),
        _ => None,
    });
    let [region] = regions.next()? else {
        return None;
    };
    let SketchProfileRegion::Loops { loops } = region else {
        return None;
    };
    if regions.any(|candidate| candidate != std::slice::from_ref(region)) {
        return None;
    }
    for (member, selection) in members.iter().zip(selections) {
        let matches = match selection {
            Some(ResolvedProfileSelection::Regions(candidate)) => {
                candidate == std::slice::from_ref(region)
            }
            Some(ResolvedProfileSelection::Loops(selected)) => {
                !selected.is_empty()
                    && selected
                        .iter()
                        .all(|profile| *profile == loops.outer() || loops.holes().contains(profile))
            }
            None => resolved_selection_member_profiles(member, sketch).is_some_and(|profiles| {
                !profiles.is_empty()
                    && profiles
                        .iter()
                        .all(|profile| *profile == loops.outer() || loops.holes().contains(profile))
            }),
        };
        if !matches {
            return None;
        }
    }
    let mut owned_holes = Vec::new();
    for hole in loops.holes().iter().copied() {
        owned_holes.push(hole);
    }
    let region = SketchProfileRegion::loops(loops.outer(), owned_holes).ok()?;
    let selected = vec![region];
    Some(ResolvedProfileSelection::Regions(selected))
}

fn resolved_selection_member_profiles(
    member: &DesignExtrudeSelectionMember,
    sketch: &crate::design::sketches::Sketch,
) -> Option<Vec<u32>> {
    let (primary, secondary) = picked_curve(member)?;
    let curve = cadmpeg_f3d_native::ids::neutral_sketch_curve_id(&sketch.id, primary, secondary);
    Some(loops_using(&sketch.profiles, &curve).collect())
}

fn resolved_selection_member_point(
    member: &DesignExtrudeSelectionMember,
    sketch: &crate::design::sketches::Sketch,
    entities: &[crate::design::sketches::SketchEntity],
) -> Option<Point3> {
    let SketchRelationOperand::Point {
        record_index,
        persistent_id,
    } = member.resolved_geometry.as_ref()?
    else {
        return None;
    };
    let record_id = cadmpeg_f3d_native::ids::neutral_sketch_record_id(&sketch.id, *record_index);
    let tag_id = persistent_id.map(|persistent_id| {
        cadmpeg_f3d_native::ids::neutral_sketch_point_id(&sketch.id, persistent_id)
    });
    let SketchGeometry::Curve(PlanarCurve::Point(position)) = &entities
        .iter()
        .find(|entity| entity.id() == &record_id && entity.sketch == sketch.id)
        .or_else(|| {
            entities
                .iter()
                .find(|entity| Some(entity.id()) == tag_id.as_ref() && entity.sketch == sketch.id)
        })?
        .geometry
    else {
        return None;
    };
    Some(sketch.frame.place(**position))
}

fn ordered_unique_profile_selections(
    selections: &[Option<ResolvedProfileSelection>],
) -> Option<ResolvedProfileSelection> {
    let mut loops = Vec::new();
    let mut regions = Vec::new();
    for selection in selections {
        match selection.as_ref()? {
            ResolvedProfileSelection::Loops(selected) if regions.is_empty() => {
                for loop_index in selected {
                    if !loops.contains(loop_index) {
                        loops.push(*loop_index);
                    }
                }
            }
            ResolvedProfileSelection::Regions(selected) if loops.is_empty() => {
                for region in selected {
                    if !regions.contains(region) {
                        regions.push(region.clone());
                    }
                }
            }
            _ => return None,
        }
    }
    if !loops.is_empty() {
        Some(ResolvedProfileSelection::Loops(loops))
    } else if !regions.is_empty() {
        Some(ResolvedProfileSelection::Regions(regions))
    } else {
        None
    }
}

pub(in crate::design) fn selection_containing_points(
    sketch: &crate::design::sketches::Sketch,
    entities: &[crate::design::sketches::SketchEntity],
    points: &[Point3],
    tolerance: f64,
    profile_work: &ProfileGeometryWork,
    ctx: &DecodeContext<'_>,
) -> Result<Option<ResolvedProfileSelection>, CodecError> {
    let mut projected = Vec::new();
    let mut unique_projected: Vec<Point2> = Vec::new();
    for point in points {
        let point = sketch.frame.project(*point);
        projected.push(point);
        if !unique_projected
            .iter()
            .any(|p| (p.u - point.u).hypot(p.v - point.v) <= tolerance)
        {
            unique_projected.push(point);
        }
    }
    let mut boundaries = Vec::new();
    let mut half_line_boundaries = Vec::new();
    let mut had_partial_boundary_match = false;
    for (index, profile) in sketch.profiles.iter().enumerate() {
        let profile_entities = profile
            .iter()
            .map(|use_| profile_work.find_entity(entities, &use_.entity))
            .collect::<Vec<_>>();
        let mut matches = true;
        for point in &projected {
            let curves = profile_entities.iter().flatten().copied();
            if !any_curve_passes(*point, curves, tolerance) {
                matches = false;
                break;
            }
        }
        let mut used_half_line_span = false;
        if matches && points.len() >= 2 && unique_projected.len() == 1 {
            let p0 = unique_projected[0];
            let on_curve = profile_entities.iter().flatten().any(|entity| {
                matches!(
                    &entity.geometry,
                    SketchGeometry::Curve(
                        PlanarCurve::Circle { .. }
                            | PlanarCurve::Arc { .. }
                            | PlanarCurve::Ellipse { .. }
                    )
                ) && point_on_sketch_curve(p0, &entity.geometry, tolerance)
            });
            if !on_curve {
                matches = false;
                had_partial_boundary_match = true;
            }
        } else if matches && unique_projected.len() == 2 {
            let p0 = unique_projected[0];
            let p1 = unique_projected[1];
            let on_single_entity = profile_entities.iter().flatten().any(|entity| {
                let on_both = point_on_sketch_curve(p0, &entity.geometry, tolerance)
                    && point_on_sketch_curve(p1, &entity.geometry, tolerance);
                if !on_both {
                    return false;
                }
                match &entity.geometry {
                    SketchGeometry::Curve(PlanarCurve::Line { start, end }) => {
                        let seg_len = (p0.u - p1.u).hypot(p0.v - p1.v);
                        let line_len = (start.u - end.u).hypot(start.v - end.v);
                        let accepted = seg_len >= 0.5 * line_len;
                        used_half_line_span |= accepted;
                        accepted
                    }
                    _ => true,
                }
            });
            if !on_single_entity {
                matches = false;
                had_partial_boundary_match = true;
            }
        } else if matches && unique_projected.len() >= 3 && profile.len() >= 2 {
            let all_lines_covered = profile_entities.iter().all(|entity| {
                entity.is_some_and(|entity| {
                    if matches!(
                        &entity.geometry,
                        SketchGeometry::Curve(PlanarCurve::Line { .. })
                    ) {
                        unique_projected
                            .iter()
                            .any(|&pt| point_on_sketch_curve(pt, &entity.geometry, tolerance))
                    } else {
                        true
                    }
                })
            });
            if !all_lines_covered {
                matches = false;
                had_partial_boundary_match = true;
            }
        }
        if matches {
            let Some(index) = u32::try_from(index).ok() else {
                return Ok(None);
            };
            boundaries.push(index);
            if used_half_line_span {
                half_line_boundaries.push(index);
            }
        }
    }
    if boundaries.len() > 1 && unique_projected.len() == 2 {
        let circle_boundaries: Vec<u32> = boundaries
            .iter()
            .copied()
            .filter(|&idx| {
                usize::try_from(idx)
                    .ok()
                    .and_then(|i| sketch.profiles.get(i))
                    .is_some_and(|prof| {
                        prof.len() == 1
                            && prof.iter().all(|use_| {
                                profile_work
                                    .find_entity(entities, &use_.entity)
                                    .is_some_and(|e| {
                                        matches!(
                                            &e.geometry,
                                            SketchGeometry::Curve(PlanarCurve::Circle { .. })
                                        )
                                    })
                            })
                    })
            })
            .collect();
        if !circle_boundaries.is_empty() {
            boundaries = circle_boundaries;
        }
    }
    if let [profile] = boundaries.as_slice() {
        if half_line_boundaries.contains(profile) {
            profile_work.note(ProfileNotes::HALF_LINE_SPAN);
        }
        let loops = vec![*profile];
        return Ok(Some(ResolvedProfileSelection::Loops(loops)));
    }
    if !boundaries.is_empty() && unique_projected.len() <= 2 {
        return Ok(None);
    }
    if boundaries.is_empty() && had_partial_boundary_match {
        return Ok(None);
    }
    if let Some(found) = arrangement_region_containing_points(
        sketch,
        entities,
        &projected,
        tolerance,
        profile_work,
        ctx,
    )? {
        if found.polyline_side_assumed {
            profile_work.note(ProfileNotes::POLYLINE_SIDE);
        }
        if found.island_absence_assumed {
            profile_work.note(ProfileNotes::ISLAND_ABSENCE);
        }
        let regions = vec![found.region];
        return Ok(Some(ResolvedProfileSelection::Regions(regions)));
    }
    if !boundaries.is_empty() {
        return Ok(None);
    }
    let Some(region) = region_containing_points(sketch, entities, points, tolerance, profile_work)
    else {
        return Ok(None);
    };
    let regions = vec![region];
    Ok(Some(ResolvedProfileSelection::Regions(regions)))
}

pub(crate) struct SketchProfileResolution<'a> {
    pub(crate) entities: &'a [DesignEntityHeader],
    pub(crate) histories: &'a [cadmpeg_f3d_native::history_records::AsmHistory],
    pub(crate) scope_histories: &'a ScopeHistories,
    pub(crate) linear_tolerance: f64,
    pub(crate) angular_tolerance: f64,
    pub(crate) paths: EntitySelectionPathResolution<'a>,
}

fn resolve_profile_curve_regions_indexed(
    group: &DesignConstructionOperandGroup,
    resolution: &EntitySelectionPathResolution<'_>,
    index: &SketchCurveIndex<'_>,
) -> Option<crate::design::profiles::ProfileRef> {
    use crate::design::profiles::{
        PlanarProfileRef, ProfileRef, SketchProfileLoops, SketchProfileRegion,
    };
    let stream = native_stream(&group.id)?;
    let (sketch, curves) =
        profile_curve_selection_candidates_indexed(group, stream, resolution, index, false, false)?;
    let source = find_by_sketch_id(resolution.sketches, sketch.as_str())?;
    let mut regions = Vec::new();
    let mut unions = Vec::new();
    let mut outlines = Vec::new();
    let mut curve_cursor = 0usize;
    for selection in stored_rings::member_selections(group, resolution.profile_curves)? {
        if !selection.valid_layout() {
            return None;
        }
        for stored_group in &selection.groups {
            let mut group_regions = Vec::new();
            for loops in std::iter::once(&stored_group.region).chain(&stored_group.further) {
                let loops = SketchProfileLoops::of_rings(loops.iter().map(|loop_| {
                    let selected = take_at(&curves, &mut curve_cursor, loop_.entries.len())?;
                    let mut distinct = HashSet::new();
                    if selected
                        .iter()
                        .flatten()
                        .any(|curve| !distinct.insert(curve))
                    {
                        return None;
                    }
                    let index = unique_matching_profile(source, |profile| {
                        profile_matches_entry_candidates(profile, selected)
                    })?;
                    Some((index, !loop_.outer))
                }))?;
                group_regions.push(SketchProfileRegion::Loops { loops });
            }
            let (first, further) = group_regions.split_first()?;
            let selected = if group_union::further_loop_regions_compose_first(further, first) {
                unions.push(first.clone());
                further
            } else {
                if !further.is_empty() && group_union::holds_lone_regions(selection) {
                    outlines.push(first.clone());
                }
                group_regions.as_slice()
            };
            for region in selected {
                record_region(region.clone(), 0, &mut Vec::new(), &mut regions);
            }
        }
    }
    if curve_cursor != curves.len() {
        return None;
    }
    regions.retain(|region| !unions.contains(region));
    group_union::remove_composed_outlines(
        &mut regions,
        &outlines,
        group_union::further_loop_regions_compose_first,
    );
    PlanarProfileRef::sketch_regions(sketch, regions)
        .ok()
        .map(ProfileRef::Planar)
}

fn sole_profile_group<'a>(
    scope: &DesignParameterScope,
    operand: &DesignSketchProfileOperand,
    groups: &ScopeGroups<'a>,
) -> Option<&'a DesignConstructionOperandGroup> {
    sole(groups.of_scope(scope).iter().copied().filter(|group| {
        group.role() == DesignOperandRole::PROFILE
            && matches!(group.members(), [member] if member.value == operand.record_index)
    }))
}

fn compact_profile_arrangement(
    scope: &DesignParameterScope,
    sketch: &crate::design::sketches::Sketch,
    resolution: &SketchCurveSelectionResolution<'_>,
    index: &SketchCurveIndex<'_>,
    scoped: ScopedExtrudeProfileResolution<'_>,
) -> Result<Option<crate::design::profiles::ProfileRef>, CodecError> {
    use crate::design::profiles::{PlanarProfileRef, ProfileRef};

    let Some(operand) = scope.extrude_profile() else {
        return Ok(None);
    };
    let Some(group) = sole_profile_group(scope, operand, resolution.groups) else {
        return Ok(None);
    };
    if !resolution
        .paths
        .profile_curves
        .iter()
        .any(|selection| selection_in_group(selection, group) && selection.compact_references())
    {
        return Ok(None);
    }
    let selected = resolve_profile_curve_arrangement_regions_indexed(
        group,
        &resolution.paths,
        index,
        scoped,
        ArrangementReading {
            allow_assumptions: false,
            unions: false,
        },
    )?;
    Ok(selected.filter(|selected| {
        matches!(selected, ProfileRef::Planar(PlanarProfileRef::SketchRegions {
            sketch: selected_sketch, ..
        }) if *selected_sketch == sketch.id)
    }))
}

#[cfg(test)]
fn compact_profile_loops(
    scope: &DesignParameterScope,
    sketch: &crate::design::sketches::Sketch,
    resolution: &SketchCurveSelectionResolution<'_>,
) -> Option<crate::design::profiles::ProfileRef> {
    let index = SketchCurveIndex::for_slice(resolution.paths.curve_identities);
    compact_profile_loops_indexed(scope, sketch, resolution, &index)
}

fn compact_profile_loops_indexed(
    scope: &DesignParameterScope,
    sketch: &crate::design::sketches::Sketch,
    resolution: &SketchCurveSelectionResolution<'_>,
    index: &SketchCurveIndex<'_>,
) -> Option<crate::design::profiles::ProfileRef> {
    if sketch.profiles.is_empty() {
        return None;
    }
    let operand = scope.extrude_profile()?;
    let group = sole_profile_group(scope, operand, resolution.groups)?;
    compact_profile_loop_selection_indexed(group, &resolution.paths, index)
}

#[cfg(test)]
fn compact_profile_loop_selection(
    group: &DesignConstructionOperandGroup,
    resolution: &EntitySelectionPathResolution<'_>,
) -> Option<crate::design::profiles::ProfileRef> {
    let index = SketchCurveIndex::for_slice(resolution.curve_identities);
    compact_profile_loop_selection_indexed(group, resolution, &index)
}

fn compact_profile_loop_selection_indexed(
    group: &DesignConstructionOperandGroup,
    resolution: &EntitySelectionPathResolution<'_>,
    index: &SketchCurveIndex<'_>,
) -> Option<crate::design::profiles::ProfileRef> {
    let mut selections = resolution
        .profile_curves
        .iter()
        .filter(|selection| selection_in_group(selection, group))
        .peekable();
    if selections.peek().is_none()
        || selections
            .any(|selection| !selection.compact_references() || !selection.complete_loop_groups())
    {
        return None;
    }
    resolve_profile_curve_regions_indexed(group, resolution, index)
}

/// Which readings of stored curve rings an arrangement search admits.
#[derive(Clone, Copy)]
struct ArrangementReading {
    allow_assumptions: bool,
    /// A first region can be the union of its further regions.
    unions: bool,
}

#[cfg(test)]
fn resolve_profile_curve_arrangement_regions(
    group: &DesignConstructionOperandGroup,
    resolution: &EntitySelectionPathResolution<'_>,
    scoped: ScopedExtrudeProfileResolution<'_>,
    reading: ArrangementReading,
) -> Result<Option<crate::design::profiles::ProfileRef>, CodecError> {
    let index = SketchCurveIndex::for_slice(resolution.curve_identities);
    resolve_profile_curve_arrangement_regions_indexed(group, resolution, &index, scoped, reading)
}

fn resolve_profile_curve_arrangement_regions_indexed(
    group: &DesignConstructionOperandGroup,
    resolution: &EntitySelectionPathResolution<'_>,
    index: &SketchCurveIndex<'_>,
    scoped: ScopedExtrudeProfileResolution<'_>,
    reading: ArrangementReading,
) -> Result<Option<crate::design::profiles::ProfileRef>, CodecError> {
    use crate::design::profiles::{PlanarProfileRef, ProfileRef};
    let ArrangementReading {
        allow_assumptions,
        unions: resolve_unions,
    } = reading;
    let Some(stream) = native_stream(&group.id) else {
        return Ok(None);
    };
    let selections = resolution
        .profile_curves
        .iter()
        .filter(|selection| selection_in_group(selection, group))
        .collect::<Vec<_>>();
    let compact = selections
        .iter()
        .any(|selection| selection.compact_references());
    if compact
        && (allow_assumptions
            || selections.iter().any(|selection| {
                selection.groups.iter().any(|group| {
                    if !resolve_unions {
                        return !group.further.is_empty()
                            || !matches!(group.region.as_slice(), [loop_] if loop_.outer);
                    }
                    let valid_further = group.further.is_empty() || group.further.len() >= 2;
                    let valid_loops = std::iter::once(&group.region)
                        .chain(&group.further)
                        .all(|loops| loops.iter().filter(|loop_| loop_.outer).count() == 1);
                    !(valid_further && valid_loops)
                })
            }))
    {
        return Ok(None);
    }
    let Some((sketch, curves)) =
        profile_curve_selection_curves_indexed(group, stream, resolution, index, compact)
    else {
        return Ok(None);
    };
    let Some(source) = find_by_sketch_id(resolution.sketches, sketch.as_str()) else {
        return Ok(None);
    };
    let mut regions = Vec::new();
    let mut assumed = false;
    let mut flags_read = false;
    let mut ring_assumptions = ProfileNotes::NONE;
    let mut coincident_direction = ProfileNotes::NONE;
    let mut unions = Vec::new();
    let mut outlines = Vec::new();
    let mut cursor = 0usize;
    let Some(selections) = stored_rings::member_selections(group, resolution.profile_curves) else {
        return Ok(None);
    };
    for selection in selections {
        if !selection.valid_layout() {
            return Ok(None);
        }
        for group in &selection.groups {
            let group_start = regions.len();
            let mut first_end = None;
            let mut unresolved_first = None;
            let mut further_found = Vec::new();
            let mut subset_further = false;
            for (position, loops) in std::iter::once(&group.region)
                .chain(&group.further)
                .enumerate()
            {
                if position == 1 {
                    first_end = Some(regions.len());
                }
                let Some(program) = loops
                    .iter()
                    .try_fold(0_usize, |len, loop_| len.checked_add(loop_.entries.len()))
                    .and_then(|len| take_at(&curves, &mut cursor, len))
                else {
                    return Ok(None);
                };
                let single_exterior = matches!(loops.as_slice(), [loop_] if loop_.outer);
                let found = if single_exterior && !compact {
                    crate::design::geometry::arrangement_region_matching_curve_program(
                        source,
                        resolution.sketch_entities,
                        program,
                        scoped.linear_tolerance,
                        scoped.profile_work,
                        scoped.ctx,
                    )?
                } else {
                    None
                };
                let Some(found) = found else {
                    if !compact {
                        if let Some(rings) = stored_loop_rings(loops, program) {
                            if let Some(selected) =
                                crate::design::geometry::arrangement_regions_matching_member_rings(
                                    source,
                                    resolution.sketch_entities,
                                    &rings,
                                    &std::collections::HashSet::new(),
                                    scoped.linear_tolerance,
                                    scoped.profile_work,
                                    scoped.ctx,
                                )?
                            {
                                if let [region] = selected.regions.as_slice() {
                                    flags_read |= allow_assumptions || !selected.identity_unique;
                                    ring_assumptions |= selected.assumed(allow_assumptions);
                                    record_region(
                                        region.clone(),
                                        position,
                                        &mut further_found,
                                        &mut regions,
                                    );
                                    continue;
                                }
                            }
                        }
                    } else if let Some(rings) =
                        stored_rings(loops, program, |use_, pieces| (use_, pieces))
                    {
                        let empty = std::collections::HashSet::new();
                        let matched =
                            crate::design::geometry::arrangement_regions_matching_counted_rings(
                                source,
                                resolution.sketch_entities,
                                (&rings, false),
                                (&empty, &empty),
                                scoped.linear_tolerance,
                                scoped.profile_work,
                                scoped.ctx,
                            )?;
                        let (matched, from_subset) = if matched.is_some() {
                            (matched, false)
                        } else if position > 0 && resolve_unions && group_start < regions.len() {
                            let subset_entities = resolution
                                .sketch_entities
                                .iter()
                                .filter(|entity| {
                                    entity.sketch == source.id && program.contains(entity.id())
                                })
                                .cloned()
                                .collect::<Vec<_>>();
                            (
                                crate::design::geometry::arrangement_regions_matching_counted_rings(
                                    source,
                                    &subset_entities,
                                    (&rings, false),
                                    (&empty, &empty),
                                    scoped.linear_tolerance,
                                    scoped.profile_work,
                                    scoped.ctx,
                                )?,
                                true,
                            )
                        } else {
                            (None, false)
                        };
                        if let Some(selected) = matched {
                            let assumptions = if resolve_unions {
                                selected.deciding(false)
                            } else {
                                selected.assumptions
                            };
                            if (resolve_unions || selected.identity_unique)
                                && ProfileNotes::PIECE_PARTITION.holds(assumptions)
                            {
                                if let [region] = selected.regions.as_slice() {
                                    ring_assumptions |= assumptions;
                                    coincident_direction |= selected.assumed(false);
                                    subset_further |= from_subset;
                                    record_region(
                                        region.clone(),
                                        position,
                                        &mut further_found,
                                        &mut regions,
                                    );
                                    continue;
                                }
                            }
                        }
                    }
                    let union_candidate =
                        resolve_unions && position == 0 && !group.further.is_empty();
                    if !single_exterior {
                        if union_candidate && loops.iter().filter(|loop_| loop_.outer).count() == 1
                        {
                            unresolved_first = Some(program_with_pieces(
                                program,
                                loops.iter().flat_map(|loop_| &loop_.entries),
                            ));
                            continue;
                        }
                        return Ok(None);
                    }
                    if !allow_assumptions {
                        if let Some(rings) = stored_loop_rings(loops, program) {
                            if let [members] = rings.as_slice() {
                                let program = program_with_pieces(members, &loops[0].entries);
                                if let Some(selected) =
                                    crate::design::geometry::member_loop_union::resolve(
                                        source,
                                        resolution.sketch_entities,
                                        &program,
                                        scoped.linear_tolerance,
                                        scoped.profile_work,
                                        scoped.ctx,
                                    )?
                                {
                                    for region in selected {
                                        record_region(
                                            region,
                                            position,
                                            &mut further_found,
                                            &mut regions,
                                        );
                                    }
                                    continue;
                                }
                            }
                        }
                    }
                    let Some(split) =
                        crate::design::geometry::arrangement_regions_of_crossing_loop(
                            source,
                            resolution.sketch_entities,
                            program,
                            scoped.linear_tolerance,
                            scoped.profile_work,
                            scoped.ctx,
                        )?
                    else {
                        if union_candidate {
                            unresolved_first =
                                Some(program_with_pieces(program, &loops[0].entries));
                            continue;
                        }
                        return Ok(None);
                    };
                    assumed = true;
                    ring_assumptions |=
                        ProfileNotes::ISLAND_ABSENCE.when(split.island_absence_assumed);
                    for region in split.regions {
                        record_region(region, position, &mut further_found, &mut regions);
                    }
                    continue;
                };
                ring_assumptions |= ProfileNotes::ISLAND_ABSENCE.when(found.island_absence_assumed);
                record_region(found.region, position, &mut further_found, &mut regions);
            }
            if let Some(first) = unresolved_first {
                if !group_union::further_regions_compose_first(
                    &further_found,
                    &first,
                    resolution.sketch_entities,
                    scoped.linear_tolerance,
                    scoped.profile_work,
                    scoped.ctx,
                )? {
                    return Ok(None);
                }
                continue;
            }
            if let Some(union) = first_end.and_then(|first_end| {
                group_union::remove_union_first_region(
                    &mut regions,
                    group_start,
                    first_end,
                    resolution.sketch_entities,
                )
            }) {
                unions.push(union);
            } else if subset_further {
                return Ok(None);
            } else if group_union::holds_lone_regions(selection)
                && first_end == group_start.checked_add(1)
            {
                outlines.extend(regions.get(group_start).cloned());
            }
        }
    }
    if cursor != curves.len() {
        return Ok(None);
    }
    regions.retain(|region| !unions.contains(region));
    group_union::remove_composed_outlines(&mut regions, &outlines, |parts, outline| {
        region_outline::boundaries_agree(
            std::slice::from_ref(outline),
            parts,
            resolution.sketch_entities,
        )
    });
    if !allow_assumptions
        && (assumed || flags_read || !ProfileNotes::PIECE_PARTITION.holds(ring_assumptions))
    {
        return Ok(None);
    }
    let profile = PlanarProfileRef::sketch_regions(sketch, regions)
        .ok()
        .map(ProfileRef::Planar);
    if profile.is_some() {
        if assumed {
            scoped.profile_work.note(ProfileNotes::CROSSING_LOOP);
        }
        if flags_read {
            scoped.profile_work.note(ProfileNotes::LOOP_FLAGS);
        }
        scoped
            .profile_work
            .note(ring_assumptions | coincident_direction);
    }
    Ok(profile)
}

fn stored_loop_rings(
    loops: &[cadmpeg_f3d_native::records::topology::entity_selection::DesignProfileCurveLoop],
    curves: &[cadmpeg_ir::design::ids::SketchEntityId],
) -> Option<Vec<Vec<crate::design::sketches::SketchEntityUse>>> {
    stored_rings(loops, curves, |use_, _| use_)
}

fn stored_rings<T>(
    loops: &[cadmpeg_f3d_native::records::topology::entity_selection::DesignProfileCurveLoop],
    curves: &[cadmpeg_ir::design::ids::SketchEntityId],
    member: impl Fn(crate::design::sketches::SketchEntityUse, [u32; 2]) -> T,
) -> Option<Vec<Vec<T>>> {
    let mut curves = curves.iter();
    loops
        .iter()
        .map(|loop_| {
            loop_
                .entries
                .iter()
                .map(|entry| {
                    let [direction @ (0 | 1), piece_ordinal, piece_count] = entry.entry_fields
                    else {
                        return None;
                    };
                    let use_ = crate::design::sketches::SketchEntityUse {
                        entity: curves.next()?.clone(),
                        reversed: direction == 1,
                    };
                    Some(member(use_, [piece_ordinal, piece_count]))
                })
                .collect()
        })
        .collect()
}

#[cfg(test)]
fn resolve_profile_curve_path(
    group: &DesignConstructionOperandGroup,
    stream: &str,
    resolution: &EntitySelectionPathResolution<'_>,
) -> Option<PathCurves> {
    let index = SketchCurveIndex::for_slice(resolution.curve_identities);
    resolve_profile_curve_path_indexed(group, stream, resolution, &index)
}

fn resolve_profile_curve_path_indexed(
    group: &DesignConstructionOperandGroup,
    stream: &str,
    resolution: &EntitySelectionPathResolution<'_>,
    index: &SketchCurveIndex<'_>,
) -> Option<PathCurves> {
    if resolution
        .profile_curves
        .iter()
        .filter(|selection| selection_in_group(selection, group))
        .any(|selection| {
            selection.compact_references()
                || selection
                    .regions()
                    .any(|loops| !matches!(loops.as_slice(), [loop_] if loop_.outer))
        })
    {
        return None;
    }
    let (sketch, curves) =
        profile_curve_selection_curves_indexed(group, stream, resolution, index, false)?;
    let mut seen = HashSet::new();
    if curves.iter().any(|curve| !seen.insert(curve)) {
        return None;
    }
    PathCurves::sketch(sketch, curves).ok()
}

fn selection_placements<'a>(
    placements: &'a [DesignSketchPlacement],
    stream: &str,
    sketch_scope: u32,
    selections: &[&cadmpeg_f3d_native::records::topology::entity_selection::DesignProfileCurveSelection],
) -> Vec<&'a DesignSketchPlacement> {
    let in_stream =
        |placement: &&DesignSketchPlacement| native_stream(&placement.id) == Some(stream);
    let scoped: Vec<_> = placements
        .iter()
        .filter(in_stream)
        .filter(|placement| placement.scope_record_index == Some(sketch_scope))
        .collect();
    if !scoped.is_empty() || selections.is_empty() {
        return scoped;
    }
    placements
        .iter()
        .filter(in_stream)
        .filter(|placement| placement.scope_record_index.is_none())
        .filter(|placement| {
            let Ok(suffix) = u32::try_from(placement.entity_id.suffix()) else {
                return false;
            };
            selections.iter().all(|selection| {
                selection.owner_text.parse::<u32>() == Ok(suffix)
                    && selection.scope_sketch_containers.contains(&suffix)
            })
        })
        .collect()
}

fn profile_matches_entry_candidates(
    profile: &[crate::design::sketches::SketchEntityUse],
    entries: &[Vec<cadmpeg_ir::design::ids::SketchEntityId>],
) -> bool {
    let single = entries.iter().all(|ids| ids.len() == 1);
    (!single || profile.len() == entries.len())
        && profile
            .iter()
            .all(|use_| entries.iter().any(|ids| ids.contains(&use_.entity)))
        && entries
            .iter()
            .all(|ids| profile.iter().any(|use_| ids.contains(&use_.entity)))
}

fn profile_curve_selection_candidates(
    group: &DesignConstructionOperandGroup,
    stream: &str,
    resolution: &EntitySelectionPathResolution<'_>,
    allow_compact_fragments: bool,
    allow_missing: bool,
) -> Option<(
    cadmpeg_ir::design::ids::SketchId,
    Vec<Vec<cadmpeg_ir::design::ids::SketchEntityId>>,
)> {
    let index = SketchCurveIndex::for_slice(resolution.curve_identities);
    profile_curve_selection_candidates_indexed(
        group,
        stream,
        resolution,
        &index,
        allow_compact_fragments,
        allow_missing,
    )
}

fn profile_curve_selection_candidates_indexed(
    group: &DesignConstructionOperandGroup,
    stream: &str,
    resolution: &EntitySelectionPathResolution<'_>,
    index: &SketchCurveIndex<'_>,
    allow_compact_fragments: bool,
    allow_missing: bool,
) -> Option<(
    cadmpeg_ir::design::ids::SketchId,
    Vec<Vec<cadmpeg_ir::design::ids::SketchEntityId>>,
)> {
    let (sketch, curves) = profile_curve_selection_names_indexed(
        group,
        stream,
        resolution,
        index,
        allow_compact_fragments,
        allow_missing,
    )?;
    let entities: std::collections::HashSet<_> = resolution
        .sketch_entities
        .iter()
        .filter(|entity| {
            entity.sketch == sketch
                && !matches!(
                    entity.geometry,
                    SketchGeometry::Curve(PlanarCurve::Point(_))
                )
        })
        .map(super::sketches::SketchEntity::id)
        .collect();
    if curves
        .iter()
        .flatten()
        .any(|curve| !entities.contains(curve))
    {
        return None;
    }
    Some((sketch, curves))
}

fn profile_curve_selection_names_indexed(
    group: &DesignConstructionOperandGroup,
    stream: &str,
    resolution: &EntitySelectionPathResolution<'_>,
    held: &SketchCurveIndex<'_>,
    allow_compact_fragments: bool,
    allow_missing: bool,
) -> Option<(
    cadmpeg_ir::design::ids::SketchId,
    Vec<Vec<cadmpeg_ir::design::ids::SketchEntityId>>,
)> {
    macro_rules! available {
        ($value:expr) => {
            match $value {
                Some(value) => value,
                None => return None,
            }
        };
    }
    let mut selections = Vec::new();
    for selection in available!(stored_rings::member_selections(
        group,
        resolution.profile_curves
    )) {
        if selection.compact_references()
            && !allow_compact_fragments
            && !selection.complete_loop_groups()
        {
            return None;
        }
        selections.push(selection);
    }
    let (sketch_scope, owner_text) = available!(selections_name_one_sketch(&selections, true));
    let owner_text = Some(owner_text);
    let mut matching_placements =
        selection_placements(resolution.placements, stream, sketch_scope, &selections).into_iter();
    let placement = available!(matching_placements.next());
    if matching_placements.next().is_some()
        || owner_text != Some(placement.entity_id.suffix().to_string().as_str())
    {
        return None;
    }
    let owner_reference = available!(u32::try_from(placement.entity_id.suffix()).ok());
    let sketch = crate::record_ids::neutral_sketch_id(placement);
    if !resolution
        .sketches
        .iter()
        .any(|candidate| candidate.id == sketch)
    {
        return None;
    }
    let mut curves = Vec::new();
    for loop_ in selections
        .iter()
        .flat_map(|selection| selection.regions().flatten())
    {
        let mut candidates = Vec::new();
        for entry in &loop_.entries {
            let name = CurveName::of_entry(
                stream,
                owner_reference,
                entry.primary_id,
                entry.secondary_id,
            );
            let ids: Vec<_> = held
                .named(name)
                .map(|curve| held.entity_id(&sketch, curve))
                .collect();
            if ids.is_empty() && !allow_missing {
                return None;
            }
            candidates.push(ids);
        }
        curves.extend(candidates);
    }
    Some((sketch, curves))
}

fn profile_curve_selection_curves(
    group: &DesignConstructionOperandGroup,
    stream: &str,
    resolution: &EntitySelectionPathResolution<'_>,
    allow_compact_fragments: bool,
) -> Option<(
    cadmpeg_ir::design::ids::SketchId,
    Vec<cadmpeg_ir::design::ids::SketchEntityId>,
)> {
    let index = SketchCurveIndex::for_slice(resolution.curve_identities);
    profile_curve_selection_curves_indexed(
        group,
        stream,
        resolution,
        &index,
        allow_compact_fragments,
    )
}

fn profile_curve_selection_curves_indexed(
    group: &DesignConstructionOperandGroup,
    stream: &str,
    resolution: &EntitySelectionPathResolution<'_>,
    index: &SketchCurveIndex<'_>,
    allow_compact_fragments: bool,
) -> Option<(
    cadmpeg_ir::design::ids::SketchId,
    Vec<cadmpeg_ir::design::ids::SketchEntityId>,
)> {
    let (sketch, entries) = profile_curve_selection_candidates_indexed(
        group,
        stream,
        resolution,
        index,
        allow_compact_fragments,
        false,
    )?;
    let curves = entries
        .into_iter()
        .map(|mut ids| (ids.len() == 1).then(|| ids.remove(0)))
        .collect::<Option<Vec<_>>>()?;
    Some((sketch, curves))
}

#[cfg(test)]
fn resolve_entity_selection_path(
    group: &DesignConstructionOperandGroup,
    resolution: &EntitySelectionPathResolution<'_>,
) -> Option<PathCurves> {
    let index = SketchCurveIndex::for_slice(resolution.curve_identities);
    resolve_entity_selection_path_indexed(group, resolution, &index)
}

fn resolve_entity_selection_path_indexed(
    group: &DesignConstructionOperandGroup,
    resolution: &EntitySelectionPathResolution<'_>,
    index: &SketchCurveIndex<'_>,
) -> Option<PathCurves> {
    macro_rules! available {
        ($value:expr) => {
            match $value {
                Some(value) => value,
                None => return None,
            }
        };
    }
    if group.members().is_empty() {
        return None;
    }
    let stream = available!(native_stream(&group.id));
    if resolution
        .profile_curves
        .iter()
        .any(|selection| selection_in_group(selection, group))
    {
        return resolve_profile_curve_path_indexed(group, stream, resolution, index);
    }
    let mut names = Vec::new();
    let mut member_records = HashSet::new();
    let mut primary_identity = None;
    let mut asset_id = None;
    let mut context_id = None;
    for (ordinal, record_index) in group
        .members()
        .iter()
        .map(|member| member.value)
        .enumerate()
    {
        let ordinal = available!(u32::try_from(ordinal).ok());
        if !member_records.insert(record_index) {
            return None;
        }
        let operand = resolution
            .operands
            .sole_member(group, ordinal, record_index)?;
        let name = CurveName::of_selection(stream, operand)?;
        if let Some(expected) = primary_identity {
            if expected != operand.primary_identity {
                return None;
            }
        } else {
            primary_identity = Some(operand.primary_identity);
        }
        if let Some(expected) = asset_id {
            if expected != operand.asset_id.as_str() {
                return None;
            }
        } else {
            asset_id = Some(operand.asset_id.as_str());
        }
        if let Some(expected) = context_id {
            if expected != operand.context_id.as_str() {
                return None;
            }
        } else {
            context_id = Some(operand.context_id.as_str());
        }
        names.push(name);
    }
    let placement = DesignSketchPlacement::sole_of_suffix(
        resolution.placements,
        stream,
        available!(primary_identity),
    )?;

    let mut selected_curve_identities = HashSet::new();
    let mut curve_identities = Vec::new();
    for name in names {
        let curve = index.sole(name)?;
        let identity = (curve.primary_id.get(), curve.secondary_id);
        if !selected_curve_identities.insert(identity) {
            return None;
        }
        curve_identities.push(curve);
    }

    let spatial_sketch = crate::record_ids::neutral_spatial_sketch_id(placement);
    if resolution
        .spatial_sketches
        .iter()
        .any(|sketch| sketch.id == spatial_sketch)
    {
        let curves = curve_identities
            .into_iter()
            .map(|curve| index.spatial_entity_id(&spatial_sketch, curve))
            .collect::<Vec<_>>();
        let mut missing: FastSet<_> = curves.iter().collect();
        for entity in resolution.spatial_sketch_entities {
            if entity.sketch == spatial_sketch {
                missing.remove(entity.id());
                if missing.is_empty() {
                    break;
                }
            }
        }
        if !missing.is_empty() {
            return None;
        }
        return PathCurves::spatial(spatial_sketch, curves).ok();
    }

    let sketch = crate::record_ids::neutral_sketch_id(placement);
    if !resolution
        .sketches
        .iter()
        .any(|candidate| candidate.id == sketch)
    {
        return None;
    }
    let curves = curve_identities
        .into_iter()
        .map(|curve| index.entity_id(&sketch, curve))
        .collect::<Vec<_>>();
    let mut missing: FastSet<_> = curves.iter().collect();
    for entity in resolution.sketch_entities {
        if entity.sketch == sketch
            && !matches!(
                entity.geometry,
                SketchGeometry::Curve(PlanarCurve::Point(_))
            )
        {
            missing.remove(entity.id());
            if missing.is_empty() {
                break;
            }
        }
    }
    if !missing.is_empty() {
        return None;
    }
    PathCurves::sketch(sketch, curves).ok()
}

/// A Sketch whose curve records name its entities.
trait CurveSpace {
    type Entity;
    type EntityId;

    fn holds(&self, entity: &Self::Entity, id: &Self::EntityId) -> bool;

    fn curve_id_in(
        &self,
        index: &SketchCurveIndex<'_>,
        curve: &SketchCurveIdentity,
    ) -> Self::EntityId;

    fn sole_entity_in<'a>(
        &self,
        index: &SketchCurveIndex<'_>,
        curve: &SketchCurveIdentity,
        entities: &'a [Self::Entity],
    ) -> Option<&'a Self::Entity> {
        let id = self.curve_id_in(index, curve);
        sole(entities.iter().filter(|entity| self.holds(entity, &id)))
    }
}

impl CurveSpace for crate::design::sketches::Sketch {
    type Entity = SketchEntity;
    type EntityId = cadmpeg_ir::design::ids::SketchEntityId;

    fn curve_id_in(
        &self,
        index: &SketchCurveIndex<'_>,
        curve: &SketchCurveIdentity,
    ) -> Self::EntityId {
        index.entity_id(&self.id, curve)
    }

    fn holds(&self, entity: &SketchEntity, id: &Self::EntityId) -> bool {
        entity.sketch == self.id && entity.id() == id
    }
}

impl CurveSpace for crate::design::sketches::SpatialSketch {
    type Entity = crate::design::sketches::SpatialSketchEntity;
    type EntityId = cadmpeg_ir::design::ids::SpatialSketchEntityId;

    fn curve_id_in(
        &self,
        index: &SketchCurveIndex<'_>,
        curve: &SketchCurveIdentity,
    ) -> Self::EntityId {
        index.spatial_entity_id(&self.id, curve)
    }

    fn holds(&self, entity: &Self::Entity, id: &Self::EntityId) -> bool {
        entity.sketch == self.id && entity.id() == id
    }
}

/// The entity of the only curve of `sketch` that has the `name`.
fn sole_named_curve<'a, S: CurveSpace>(
    name: CurveName<'_>,
    sketch: &S,
    curve_identities: &[SketchCurveIdentity],
    entities: &'a [S::Entity],
) -> Option<&'a S::Entity> {
    let index = SketchCurveIndex::for_slice(curve_identities);
    sole_named_curve_indexed(name, sketch, &index, entities)
}

fn sole_named_curve_indexed<'a, S: CurveSpace>(
    name: CurveName<'_>,
    sketch: &S,
    index: &SketchCurveIndex<'_>,
    entities: &'a [S::Entity],
) -> Option<&'a S::Entity> {
    sketch.sole_entity_in(index, index.sole(name)?, entities)
}

/// The entity of the only curve of `sketch` that `member` names.
fn sole_member_curve<'a, S: CurveSpace>(
    stream: &str,
    owner_reference: u32,
    member: &DesignSketchProfileRegionMember,
    sketch: &S,
    curve_identities: &[SketchCurveIdentity],
    entities: &'a [S::Entity],
) -> Option<&'a S::Entity> {
    let name = CurveName::of_member(stream, owner_reference, member);
    sole_named_curve(name, sketch, curve_identities, entities)
}

fn sole_member_curve_indexed<'a, S: CurveSpace>(
    stream: &str,
    owner_reference: u32,
    member: &DesignSketchProfileRegionMember,
    sketch: &S,
    index: &SketchCurveIndex<'_>,
    entities: &'a [S::Entity],
) -> Option<&'a S::Entity> {
    let name = CurveName::of_member(stream, owner_reference, member);
    sole_named_curve_indexed(name, sketch, index, entities)
}

fn sketch_profile_member_entity_indexed<'a>(
    stream: &str,
    owner_reference: u32,
    member: &DesignSketchProfileRegionMember,
    sketch: &crate::design::sketches::Sketch,
    curve_identities: &[SketchCurveIdentity],
    sketch_entities: &'a [crate::design::sketches::SketchEntity],
    fast: Option<&ExtrudeFastIndex<'a>>,
) -> Option<&'a cadmpeg_ir::design::ids::SketchEntityId> {
    let name = CurveName::of_member(stream, owner_reference, member);
    let Some(fast) = fast else {
        return sole_named_curve(name, sketch, curve_identities, sketch_entities)
            .map(SketchEntity::id);
    };
    let curve = fast.curves.sole(name)?;
    let entity_id = sketch.curve_id_in(&fast.curves, curve);
    let entity = fast.entities_by_sketch_id.get(&(&sketch.id, &entity_id))?;
    Some((*entity)?.id())
}

pub(super) fn sketch_profile_member_split_carrier(
    stream: &str,
    owner_reference: u32,
    member: &DesignSketchProfileRegionMember,
    sketch: &crate::design::sketches::Sketch,
    curve_identities: &[SketchCurveIdentity],
    sketch_entities: &[crate::design::sketches::SketchEntity],
    linear_tolerance: f64,
) -> Option<Vec<cadmpeg_ir::design::ids::SketchEntityId>> {
    let name = CurveName {
        secondary: None,
        ..CurveName::of_member(stream, owner_reference, member)
    };
    let index = SketchCurveIndex::for_slice(curve_identities);
    let curves: Vec<_> = index.named(name).collect();
    if curves.len() < 2 {
        return None;
    }
    let matched: Vec<_> = curves
        .into_iter()
        .map(|curve| sketch.sole_entity_in(&index, curve, sketch_entities))
        .collect::<Option<_>>()?;
    crate::design::geometry::entities_share_carrier(&matched, linear_tolerance).then(|| {
        matched
            .into_iter()
            .map(|entity| entity.id().clone())
            .collect()
    })
}

pub(crate) fn resolved_sketch_profile_regions(
    stream: &str,
    profile: &DesignSketchProfileOperand,
    sketch: &crate::design::sketches::Sketch,
    curve_identities: &[SketchCurveIdentity],
    sketch_entities: &[crate::design::sketches::SketchEntity],
    linear_tolerance: f64,
) -> Option<Vec<crate::design::profiles::SketchProfileRegion>> {
    resolved_sketch_profile_regions_indexed(
        stream,
        profile,
        sketch,
        (curve_identities, sketch_entities),
        linear_tolerance,
        false,
        None,
    )
}

fn resolved_sketch_profile_regions_indexed(
    stream: &str,
    profile: &DesignSketchProfileOperand,
    sketch: &crate::design::sketches::Sketch,
    (curve_identities, sketch_entities): (
        &[SketchCurveIdentity],
        &[crate::design::sketches::SketchEntity],
    ),
    linear_tolerance: f64,
    whole: bool,
    fast: Option<&ExtrudeFastIndex<'_>>,
) -> Option<Vec<crate::design::profiles::SketchProfileRegion>> {
    use crate::design::profiles::{SketchProfileLoops, SketchProfileRegion};

    let selection = profile.planar_region_selection()?;
    let owner_reference = u32::try_from(profile.entity_id.suffix()).ok()?;
    let mut regions = Vec::new();
    let mut outers = HashSet::new();
    let mut all_holes = HashSet::new();
    for selected in selection.selected_regions() {
        let groups = if whole {
            vec![selected.own]
        } else {
            selected.resolution()?
        };
        for rings in groups {
            let loops = SketchProfileLoops::of_rings(rings.into_iter().map(|ring| {
                if ring.has_extended_incidence() {
                    return None;
                }
                let members = ring
                    .members
                    .iter()
                    .map(|member| {
                        sketch_profile_member_entity_indexed(
                            stream,
                            owner_reference,
                            member,
                            sketch,
                            curve_identities,
                            sketch_entities,
                            fast,
                        )
                    })
                    .collect::<Option<Vec<_>>>()?;
                let index =
                    explicit_region_matching_loop_index(&members, sketch).or_else(|| {
                        let index = loop_holding(&members, sketch)?;
                        let pieces = members
                            .iter()
                            .zip(&ring.members)
                            .map(|(entity, member)| {
                                (*entity, member.incidence_values.map(u32::from))
                            })
                            .collect::<Vec<_>>();
                        (!leaves_out_pieces(&pieces, sketch_entities, linear_tolerance))
                            .then_some(index)
                    })?;
                Some((index, ring.hole))
            }))?;
            if !outers.insert(loops.outer())
                || !loops.holes().iter().all(|hole| all_holes.insert(*hole))
            {
                return None;
            }
            regions.push(SketchProfileRegion::Loops { loops });
        }
    }
    (!regions.is_empty()).then_some(regions)
}

fn loop_holding(
    members: &[&cadmpeg_ir::design::ids::SketchEntityId],
    sketch: &crate::design::sketches::Sketch,
) -> Option<u32> {
    let index = sole_loop(loops_using(&sketch.profiles, *members.first()?))?;
    let profile = &sketch.profiles[index_from_u32(index)];
    members
        .iter()
        .all(|member| profile.uses(member))
        .then_some(index)
}

fn named_region_curves(
    stream: &str,
    operand: &DesignSketchProfileOperand,
    sketch: &crate::design::sketches::Sketch,
    paths: &EntitySelectionPathResolution<'_>,
    fast: Option<&ExtrudeFastIndex<'_>>,
) -> HashSet<cadmpeg_ir::design::ids::SketchEntityId> {
    let Some(suffix) = u32::try_from(operand.entity_id.suffix()).ok() else {
        return HashSet::new();
    };
    operand
        .planar_region_selection()
        .and_then(DesignSketchProfileRegionSelection::resolution_regions)
        .into_iter()
        .flatten()
        .flat_map(|region| region.members.iter())
        .filter_map(|member| {
            sketch_profile_member_entity_indexed(
                stream,
                suffix,
                member,
                sketch,
                paths.curve_identities,
                paths.sketch_entities,
                fast,
            )
            .cloned()
        })
        .collect()
}

fn record_region(
    region: crate::design::profiles::SketchProfileRegion,
    position: usize,
    further_found: &mut Vec<crate::design::profiles::SketchProfileRegion>,
    regions: &mut Vec<crate::design::profiles::SketchProfileRegion>,
) {
    if position > 0 {
        further_found.push(region.clone());
    }
    if !regions.contains(&region) {
        regions.push(region);
    }
}

fn program_with_pieces<'a, T: Clone>(
    items: &[T],
    entries: impl IntoIterator<
        Item = &'a cadmpeg_f3d_native::records::topology::entity_selection::DesignProfileCurveEntry,
    >,
) -> Vec<(T, [u32; 2])> {
    items
        .iter()
        .zip(entries)
        .map(|(item, entry)| (item.clone(), [entry.entry_fields[1], entry.entry_fields[2]]))
        .collect()
}

fn unique_matching_profile(
    sketch: &crate::design::sketches::Sketch,
    matches: impl Fn(&[crate::design::sketches::SketchEntityUse]) -> bool,
) -> Option<u32> {
    let mut matching = sketch
        .profiles
        .iter()
        .enumerate()
        .filter(|(_, profile)| matches(profile));
    let (index, _) = matching.next()?;
    if matching.next().is_some() {
        return None;
    }
    u32::try_from(index).ok()
}

fn explicit_region_matching_loop_index(
    exp_members: &[&cadmpeg_ir::design::ids::SketchEntityId],
    sketch: &crate::design::sketches::Sketch,
) -> Option<u32> {
    if exp_members.is_empty() {
        return None;
    }
    let mut expected = exp_members.to_vec();
    expected.sort_unstable();
    unique_matching_profile(sketch, |loop_uses| {
        if loop_uses.len() != expected.len() {
            return false;
        }
        let mut actual: Vec<_> = loop_uses.iter().map(|usage| &usage.entity).collect();
        actual.sort_unstable();
        actual == expected
    })
}

fn coincident_spatial_profile_geometry(
    first: &crate::design::sketches::SpatialSketchGeometry,
    second: &crate::design::sketches::SpatialSketchGeometry,
    linear_tolerance: f64,
    angular_tolerance: f64,
) -> bool {
    let (
        SpatialSketchGeometry::Circle {
            center: first_center,
            normal: first_normal,
            radius: first_radius,
            ..
        },
        SpatialSketchGeometry::Circle {
            center: second_center,
            normal: second_normal,
            radius: second_radius,
            ..
        },
    ) = (first, second)
    else {
        return false;
    };
    if !linear_tolerance.is_finite()
        || linear_tolerance < 0.0
        || !angular_tolerance.is_finite()
        || angular_tolerance < 0.0
    {
        return false;
    }
    let center_delta = Vector3::new(
        first_center.x - second_center.x,
        first_center.y - second_center.y,
        first_center.z - second_center.z,
    );
    let first_normal = *first_normal.to_unit_length_charted().as_raw();
    let second_normal = *second_normal.to_unit_length_charted().as_raw();
    let normal_angle = first_normal
        .cross(second_normal)
        .norm()
        .atan2(first_normal.dot(second_normal).abs());
    center_delta.norm() <= linear_tolerance
        && (first_radius.get() - second_radius.get()).abs() <= linear_tolerance
        && normal_angle <= angular_tolerance
}

#[cfg(test)]
fn resolved_spatial_sketch_profile_regions(
    stream: &str,
    profile: &DesignSketchProfileOperand,
    spatial_sketch: &crate::design::sketches::SpatialSketch,
    resolution: &SketchProfileResolution<'_>,
) -> Option<Vec<u32>> {
    let index = SketchCurveIndex::for_slice(resolution.paths.curve_identities);
    resolved_spatial_sketch_profile_regions_indexed(
        stream,
        profile,
        spatial_sketch,
        resolution,
        &index,
    )
}

fn resolved_spatial_sketch_profile_regions_indexed(
    stream: &str,
    profile: &DesignSketchProfileOperand,
    spatial_sketch: &crate::design::sketches::SpatialSketch,
    resolution: &SketchProfileResolution<'_>,
    index: &SketchCurveIndex<'_>,
) -> Option<Vec<u32>> {
    let frame = spatial_regions::SpatialFrame {
        stream,
        operand: Some(profile),
        sketch: spatial_sketch,
        curve_identities: resolution.paths.curve_identities,
        entities: resolution.paths.spatial_sketch_entities,
        histories: &[],
        state_ids: None,
        linear_tolerance: resolution.linear_tolerance,
        angular_tolerance: resolution.angular_tolerance,
    };
    let Some(selection) = profile.region_selection.as_ref() else {
        let count = u32::try_from(spatial_sketch.profiles.len()).ok()?;
        let all: Vec<u32> = (0..count).collect();
        return match spatial_regions::distinct_profiles(&frame, &all)?.as_slice() {
            [only] => Some(vec![*only]),
            _ => None,
        };
    };
    if selection.has_extended_incidence() || !spatial_regions::regions_without_holes(selection) {
        return None;
    }
    let Ok(owner_reference) = u32::try_from(profile.entity_id.suffix()) else {
        return None;
    };
    let mut resolved = Vec::new();
    for region in selection.resolution_regions()? {
        let first_member = region.members.first()?;
        let first = sole_member_curve_indexed(
            stream,
            owner_reference,
            first_member,
            spatial_sketch,
            index,
            resolution.paths.spatial_sketch_entities,
        )?;
        let profile_index = sole_loop(loops_using(&spatial_sketch.profiles, first.id()))?;
        let selected_profile = spatial_sketch
            .profiles
            .get(usize::try_from(profile_index).ok()?)?;
        for member in &region.members[1..] {
            let entity = sole_member_curve_indexed(
                stream,
                owner_reference,
                member,
                spatial_sketch,
                index,
                resolution.paths.spatial_sketch_entities,
            )?;
            if selected_profile.uses(entity.id()) {
                continue;
            }
            let coincident = selected_profile.boundary.iter().any(|use_| {
                resolution
                    .paths
                    .spatial_sketch_entities
                    .iter()
                    .find(|candidate| {
                        candidate.sketch == spatial_sketch.id && candidate.id() == &use_.entity
                    })
                    .is_some_and(|candidate| {
                        coincident_spatial_profile_geometry(
                            &candidate.geometry,
                            &entity.geometry,
                            resolution.linear_tolerance,
                            resolution.angular_tolerance,
                        )
                    })
            });
            if !coincident {
                return None;
            }
        }
        if resolved.contains(&profile_index) {
            return None;
        }
        resolved.push(profile_index);
    }
    spatial_regions::distinct_profiles(&frame, &resolved)
}

fn spatial_profile_containing_entity(
    sketch: &crate::design::sketches::SpatialSketch,
    entity: &cadmpeg_ir::design::ids::SpatialSketchEntityId,
) -> Option<u32> {
    sole_loop(loops_using(&sketch.profiles, entity))
}

fn native_group_profile(
    group: &DesignConstructionOperandGroup,
    profile: Option<&DesignSketchProfileOperand>,
    resolution: &SketchProfileResolution<'_>,
) -> crate::design::profiles::PlanarProfileRef {
    use crate::design::profiles::PlanarProfileRef;
    let native = || PlanarProfileRef::Native(group.id.clone());
    let curve_selection = resolution
        .paths
        .profile_curves
        .iter()
        .find(|selection| selection_in_group(selection, group));
    let placement = native_stream(&group.id).and_then(|stream| match (profile, curve_selection) {
        (Some(profile), _) => DesignSketchPlacement::sole_of_sketch(
            resolution.paths.placements,
            stream,
            &profile.entity_id,
        ),
        (None, Some(selection)) => {
            let owner = selection.owner_text.parse::<u64>().ok()?;
            let selected = selection_placements(
                resolution.paths.placements,
                stream,
                selection.sketch_scope_record_index,
                &[selection],
            );
            sole(
                selected
                    .into_iter()
                    .filter(|placement| placement.entity_id.suffix() == owner),
            )
        }
        (None, None) => None,
    });
    let Some(placement) = placement else {
        return native();
    };
    let sketch = crate::record_ids::neutral_sketch_id(placement);
    if !resolution
        .paths
        .sketches
        .iter()
        .any(|candidate| candidate.id == sketch)
    {
        return native();
    }
    PlanarProfileRef::sketch_selection(sketch, vec![group.id.clone()]).unwrap_or_else(|_| native())
}

/// The profile that the stored rings of `group` state by themselves, and the
/// losses of this reading.
fn own_ring_group_profile(
    group: &DesignConstructionOperandGroup,
    operand: Option<&DesignSketchProfileOperand>,
    feature_id: &cadmpeg_ir::design::ids::FeatureId,
    path: &EntitySelectionPathResolution<'_>,
    scoped: ScopedExtrudeProfileResolution<'_>,
) -> Result<
    Option<(
        crate::design::profiles::PlanarProfileRef,
        Vec<cadmpeg_ir::report::loss::LossNote>,
    )>,
    CodecError,
> {
    own_ring_reading(feature_id, scoped, |isolated, coincident| {
        own_rings::of_revolve(group, operand, path, isolated, coincident)
    })
}

/// The first reading of stored rings by themselves that `read` gives, and the
/// losses of this reading.
fn own_ring_reading(
    feature_id: &cadmpeg_ir::design::ids::FeatureId,
    scoped: ScopedExtrudeProfileResolution<'_>,
    read: impl Fn(
        ScopedExtrudeProfileResolution<'_>,
        own_rings::Coincident,
    ) -> Result<Option<crate::design::profiles::PlanarProfileRef>, CodecError>,
) -> Result<
    Option<(
        crate::design::profiles::PlanarProfileRef,
        Vec<cadmpeg_ir::report::loss::LossNote>,
    )>,
    CodecError,
> {
    for coincident in std::iter::once(own_rings::Coincident::Assumed)
        .chain(own_rings::Coincident::OF_EDITED_SKETCH)
    {
        let work = scoped.profile_work.with_isolated_flags();
        let isolated = ScopedExtrudeProfileResolution {
            profile_work: &work,
            ..scoped
        };
        let own = read(isolated, coincident)?;
        if work.skipped() {
            scoped.profile_work.note_skips_of(&work);
            scoped.profile_work.finish_selection();
        }
        if let Some(own) = own {
            let before = work.coincident_selections();
            work.finish_selection();
            let mut losses = work.coincident_losses(before, &format!("Feature {feature_id}"));
            losses.extend(own_ring_losses(feature_id, coincident, ""));
            return Ok(Some((own, losses)));
        }
    }
    Ok(None)
}

/// The profile that the stored rings of `group` state without the curves that
/// their Sketch lost, and the losses of this reading.
fn stale_ring_group_profile(
    group: &DesignConstructionOperandGroup,
    operand: Option<&DesignSketchProfileOperand>,
    feature_id: &cadmpeg_ir::design::ids::FeatureId,
    path: &EntitySelectionPathResolution<'_>,
    scoped: ScopedExtrudeProfileResolution<'_>,
    curves: &SketchCurveIndex<'_>,
) -> Result<
    Option<(
        crate::design::profiles::PlanarProfileRef,
        Vec<cadmpeg_ir::report::loss::LossNote>,
    )>,
    CodecError,
> {
    stale_ring_reading(feature_id, scoped, |isolated| {
        absent_curves::from_revolve_rings(group, operand, path, isolated, curves)
    })
}

/// The profile that `read` gives for stored rings whose Sketch lost curves, and
/// the losses of this reading.
fn stale_ring_reading(
    feature_id: &cadmpeg_ir::design::ids::FeatureId,
    scoped: ScopedExtrudeProfileResolution<'_>,
    read: impl FnOnce(
        ScopedExtrudeProfileResolution<'_>,
    ) -> Result<Option<absent_curves::StaleProfile>, CodecError>,
) -> Result<
    Option<(
        crate::design::profiles::PlanarProfileRef,
        Vec<cadmpeg_ir::report::loss::LossNote>,
    )>,
    CodecError,
> {
    let work = scoped.profile_work.with_isolated_flags();
    let isolated = ScopedExtrudeProfileResolution {
        profile_work: &work,
        ..scoped
    };
    let stale = read(isolated)?;
    if work.skipped() {
        scoped.profile_work.note_skips_of(&work);
        scoped.profile_work.finish_selection();
    }
    let Some(absent_curves::StaleProfile { selected, reading }) = stale else {
        return Ok(None);
    };
    let before = work.coincident_selections();
    work.finish_selection();
    let mut losses = work.coincident_losses(before, &format!("Feature {feature_id}"));
    losses.push(
        crate::loss::F3dLossCode::FeatureProfileRegionIdentitiesStale
            .note(format!(
                "Feature {feature_id} takes its profile from its stored rings {reading}."
            ))
            .with_entity(feature_id.as_str()),
    );
    Ok(Some((selected, losses)))
}

fn unresolved_group_reason(
    scope: &DesignParameterScope,
    profile: &crate::design::profiles::ProfileRef,
    operand: Option<&DesignSketchProfileOperand>,
    resolution: &SketchProfileResolution<'_>,
) -> Option<String> {
    use crate::design::profiles::{PlanarProfileRef, ProfileRef};
    let sketch = match profile {
        ProfileRef::Planar(PlanarProfileRef::SketchSelection { sketch, .. }) => sketch,
        ProfileRef::Planar(PlanarProfileRef::Native(_)) => {
            return Some("a native pick: its selection names no single planar Sketch".to_owned())
        }
        ProfileRef::SpatialSketchSelection { sketch, .. } => {
            return Some(format!(
                "a native pick within spatial Sketch {sketch}: its selection matches no single unambiguous boundary"
            ))
        }
        _ => return None,
    };
    let held = find_by_sketch_id(resolution.paths.sketches, sketch.as_str())?;
    let stream = native_stream(&scope.id)?;
    if let Some(operand) = operand.filter(|operand| operand.planar_region_selection().is_some()) {
        return Some(format!(
            "a native pick within its Sketch: {}",
            unresolved_region_reason(
                stream,
                operand,
                held,
                resolution.paths.curve_identities,
                resolution.paths.sketch_entities,
            )
        ));
    }
    if let Some(record) = operand.and_then(|operand| operand.text_record_index) {
        return Some(format!(
            "a native pick within its Sketch: Sketch {sketch} does not hold its text {record}"
        ));
    }
    resolution.paths.profile_curves
        .iter()
        .any(|selection| {
            native_stream(&selection.id) == Some(stream)
                && selection.scope_record_index == scope.record_index
        })
        .then(|| {
            let stated = match operand {
                Some(_) => "its whole Sketch",
                None => "a native pick within its Sketch",
            };
            format!("{stated}: its curve selections bound no unique region of the curve arrangement of Sketch {sketch}")
        })
}

/// The text of `sketch` that a profile operand picks by its record.
fn picked_text(
    record: u32,
    sketch: cadmpeg_ir::design::ids::SketchId,
    entities: &[SketchEntity],
) -> Option<crate::design::profiles::PlanarProfileRef> {
    let text = entities.iter().find(|entity| {
        entity.sketch == sketch
            && matches!(&entity.geometry, SketchGeometry::Text(text) if text.record_index == record)
    })?;
    crate::design::profiles::PlanarProfileRef::sketch_entities(sketch, vec![text.id().clone()]).ok()
}

pub(crate) struct BoundSketchSelections {
    pub(crate) losses: Vec<cadmpeg_ir::report::loss::LossNote>,
    pub(crate) profiles: HashMap<(String, u32), crate::design::profiles::PlanarProfileRef>,
    /// The profile of each Loft section and of each Sweep with curve
    /// selections or a spatial Sketch, by stream, scope record and group record.
    pub(crate) loft_sections: HashMap<(String, u32, u32), crate::design::profiles::ProfileRef>,
}

pub(crate) fn bind_loft_and_revolve_sketch_selections(
    ctx: &DecodeContext<'_>,
    profile_work: &ProfileGeometryWork,
    scan: &ContainerScan,
    groups: &mut [DesignConstructionOperandGroup],
    header_index: &OperandHeaderIndex,
    resolution: &SketchProfileResolution<'_>,
    (scopes, revolutions): (&[DesignParameterScope], &mut [Revolution<'_>]),
) -> Result<BoundSketchSelections, CodecError> {
    use crate::design::profiles::{PlanarProfileRef, ProfileRef};

    let scoped = ScopedExtrudeProfileResolution {
        entities: resolution.paths.sketch_entities,
        spatial_entities: resolution.paths.spatial_sketch_entities,
        histories: &[],
        linear_tolerance: resolution.linear_tolerance,
        angular_tolerance: resolution.angular_tolerance,
        profile_work,
        ctx,
    };
    let mut losses = Vec::new();
    let curve_index = SketchCurveIndex::for_slice(resolution.paths.curve_identities);
    let _active_curves = curve_index.install_active();
    let requested_revolve_profiles: FastSet<_> = revolutions
        .iter()
        .map(|revolution| revolution.group.as_str())
        .collect();
    let coincident = RefCell::new(Vec::new());
    let mut resolved_revolve_profiles = FastMap::default();
    let mut inferred = FastSet::default();
    for group in groups.iter().filter(|group| {
        matches!(
            group.role(),
            DesignOperandRole::PROFILE | DesignOperandRole::ROLE_0X43
        ) && group.members().len() == 1
            && requested_revolve_profiles.contains(group.id.as_str())
    }) {
        let Some(stream) = native_stream(&group.id) else {
            continue;
        };
        let owner = revolutions
            .iter()
            .find(|revolution| revolution.group == group.id)
            .map(|revolution| revolution.scope);
        let _selection = profile_work.open_selection(selection_owner(owner, group), &coincident);
        let Some(entry) = scan.design_stream_entry_for_scope(ContainerRole::Bulkstream, stream)
        else {
            continue;
        };
        let bytes = scan.entry_bytes(&entry.name)?;
        let Some(header) = header_index.get(&(stream, group.members()[0].value)) else {
            continue;
        };
        let profile = parse_sketch_profile(
            bytes,
            stream,
            group.scope_reference_ordinal,
            header,
            resolution.entities,
        );
        if resolution
            .paths
            .profile_curves
            .iter()
            .any(|selection| selection_in_group(selection, group))
        {
            let path_resolution = resolution.paths;
            let selected = match resolve_profile_curve_regions_indexed(
                group,
                &path_resolution,
                &curve_index,
            ) {
                Some(selected) => Some(selected),
                None => {
                    let (selected, assumed) = profile_work.assuming(|| {
                        resolve_profile_curve_arrangement_regions_indexed(
                            group,
                            &path_resolution,
                            &curve_index,
                            scoped,
                            ArrangementReading {
                                allow_assumptions: false,
                                unions: true,
                            },
                        )
                    });
                    if assumed {
                        inferred.insert(group.id.clone());
                    }
                    selected?
                }
            };
            let selected = if selected.is_none() {
                if let Some(profile) = profile.as_ref() {
                    if let Some(placement) = DesignSketchPlacement::sole_of_sketch(
                        resolution.paths.placements,
                        stream,
                        &profile.entity_id,
                    ) {
                        let id = crate::record_ids::neutral_sketch_id(placement);
                        if let Some(sketch) =
                            find_by_sketch_id(resolution.paths.sketches, id.as_str())
                        {
                            region_members::resolve(
                                stream,
                                profile,
                                sketch,
                                resolution.paths.curve_identities,
                                resolution.paths.sketch_entities,
                                scoped,
                                region_members::Reading::STATED,
                            )?
                            .map(ProfileRef::Planar)
                        } else {
                            None
                        }
                    } else {
                        None
                    }
                } else {
                    None
                }
            } else {
                selected
            };
            if let Some(selected) = selected {
                resolved_revolve_profiles.insert(group.id.clone(), (selected, profile));
            } else {
                resolved_revolve_profiles.insert(
                    group.id.clone(),
                    (
                        ProfileRef::Planar(native_group_profile(
                            group,
                            profile.as_ref(),
                            resolution,
                        )),
                        profile,
                    ),
                );
            }
            continue;
        }
        let Some(profile) = profile else {
            if let Some(selected) =
                resolve_entity_selection_profile_indexed(group, &resolution.paths, &curve_index)
            {
                resolved_revolve_profiles.insert(group.id.clone(), (selected, None));
            }
            continue;
        };
        let Some(placement) = DesignSketchPlacement::sole_of_sketch(
            resolution.paths.placements,
            stream,
            &profile.entity_id,
        ) else {
            continue;
        };
        let spatial_sketch_id = crate::record_ids::neutral_spatial_sketch_id(placement);
        let resolved = if let Some(spatial_sketch) = find_by_sketch_id(
            resolution.paths.spatial_sketches,
            spatial_sketch_id.as_str(),
        ) {
            let id = spatial_sketch_id.clone();
            if let Some(profiles) = resolved_spatial_sketch_profile_regions_indexed(
                stream,
                &profile,
                spatial_sketch,
                resolution,
                &curve_index,
            ) {
                match ProfileRef::spatial_sketch_profiles(id, profiles) {
                    Ok(profile) => profile,
                    Err(_) => ProfileRef::Planar(PlanarProfileRef::Native(group.id.clone())),
                }
            } else {
                let group_id = group.id.clone();
                match ProfileRef::spatial_sketch_selection(id, vec![group_id]) {
                    Ok(profile) => profile,
                    Err(_) => ProfileRef::Planar(PlanarProfileRef::Native(group.id.clone())),
                }
            }
        } else {
            let sketch = crate::record_ids::neutral_sketch_id(placement);
            if !resolution
                .paths
                .sketches
                .iter()
                .any(|candidate| candidate.id == sketch)
            {
                continue;
            }
            let source = find_by_sketch_id(resolution.paths.sketches, sketch.as_str());
            if profile.planar_region_selection().is_some() {
                let selected = if let Some(source) = source {
                    let (resolved, assumed) = profile_work.assuming(|| {
                        let selected =
                            planar_selection_regions(stream, &profile, source, resolution, scoped)?;
                        if selected.is_some() {
                            return Ok((selected, None));
                        }
                        region_members::resolve_assumed_boundary(
                            stream,
                            &profile,
                            source,
                            resolution.paths.curve_identities,
                            resolution.paths.sketch_entities,
                            scoped,
                            revolutions
                                .iter()
                                .find(|revolution| {
                                    revolution.group == group.id && revolution.stored.turns_full()
                                })
                                .and_then(|revolution| revolution.axis.as_ref()),
                        )
                    });
                    let (selected, bridge) = resolved?;
                    losses.extend(bridge);
                    if assumed {
                        inferred.insert(group.id.clone());
                    }
                    selected
                } else {
                    None
                };
                let Some(selected) = selected else {
                    resolved_revolve_profiles.insert(
                        group.id.clone(),
                        (
                            ProfileRef::Planar(native_group_profile(
                                group,
                                Some(&profile),
                                resolution,
                            )),
                            Some(profile),
                        ),
                    );
                    continue;
                };
                ProfileRef::Planar(selected)
            } else if let Some(record) = profile.text_record_index {
                ProfileRef::Planar(
                    picked_text(record, sketch, resolution.paths.sketch_entities)
                        .unwrap_or_else(|| native_group_profile(group, Some(&profile), resolution)),
                )
            } else {
                ProfileRef::Planar(PlanarProfileRef::Sketch(sketch))
            }
        };
        if matches!(&resolved, ProfileRef::Planar(PlanarProfileRef::Native(_))) {
            continue;
        }
        resolved_revolve_profiles.insert(group.id.clone(), (resolved, Some(profile)));
    }
    drop(requested_revolve_profiles);
    let requested_loft_profiles: FastSet<_> = scopes
        .iter()
        .filter(|scope| {
            scope.kind() == cadmpeg_f3d_native::records::feature::scope::DesignFeatureKind::Loft
        })
        .map(|scope| (native_stream(&scope.id), scope.record_index))
        .collect();
    let mut resolved_profiles = FastMap::default();
    for group in groups.iter().filter(|group| {
        matches!(
            group.role(),
            DesignOperandRole::PROFILE | DesignOperandRole::ROLE_0X43
        ) && !group.members().is_empty()
            && requested_loft_profiles
                .contains(&(native_stream(&group.id), group.scope_record_index))
    }) {
        let Some(stream) = native_stream(&group.id) else {
            continue;
        };
        let owner = scope_of_record(scopes, stream, group.scope_record_index);
        let _selection = profile_work.open_selection(selection_owner(owner, group), &coincident);
        let Some(entry) = scan.design_stream_entry_for_scope(ContainerRole::Bulkstream, stream)
        else {
            continue;
        };
        let bytes = scan.entry_bytes(&entry.name)?;
        let profile = (group.members().len() == 1)
            .then(|| {
                let header = header_index.get(&(stream, group.members()[0].value))?;
                parse_sketch_profile(
                    bytes,
                    stream,
                    group.scope_reference_ordinal,
                    header,
                    resolution.entities,
                )
            })
            .flatten();
        let curve_selections = loft_curve_selections(group, resolution.paths.profile_curves);
        if profile.is_none() && curve_selections.is_none() {
            continue;
        }
        if curve_selections.as_ref().is_some_and(|selections| {
            selections.iter().any(|selection| {
                selection
                    .regions()
                    .any(|loops| matches!(loops.as_slice(), [loop_] if !loop_.outer))
            })
        }) {
            continue;
        }
        let placement = match (&profile, curve_selections.as_deref()) {
            (Some(profile), _) => {
                let Some(placement) = DesignSketchPlacement::sole_of_sketch(
                    resolution.paths.placements,
                    stream,
                    &profile.entity_id,
                ) else {
                    continue;
                };
                placement
            }
            (None, Some(selections)) => {
                let Some((sketch_scope, owner_text)) = selections_name_one_sketch(selections, true)
                else {
                    continue;
                };
                let mut matches = selection_placements(
                    resolution.paths.placements,
                    stream,
                    sketch_scope,
                    selections,
                )
                .into_iter();
                let Some(placement) = matches.next() else {
                    continue;
                };
                if matches.next().is_some()
                    || owner_text != placement.entity_id.suffix().to_string().as_str()
                {
                    continue;
                }
                placement
            }
            (None, None) => continue,
        };
        let spatial_sketch_id = crate::record_ids::neutral_spatial_sketch_id(placement);
        let resolved = if let Some(spatial_sketch) = find_by_sketch_id(
            resolution.paths.spatial_sketches,
            spatial_sketch_id.as_str(),
        ) {
            let id = spatial_sketch_id.clone();
            let section = match loft_spatial_section(
                stream,
                group,
                placement,
                profile.as_ref(),
                curve_selections.as_deref(),
                spatial_sketch,
                (resolution, &curve_index),
            ) {
                Ok(section) => forms_one_chain(section, resolution, ctx)?,
                Err(reason) => Err(reason),
            };
            match section {
                Ok(resolved) => resolved,
                Err(reason) => {
                    losses.push(
                        section_owner(scopes, stream, group)
                            .unresolved(&format!("spatial Sketch {id}"), &reason),
                    );
                    ProfileRef::spatial_sketch_selection(id, vec![group.id.clone()]).unwrap_or_else(
                        |_| ProfileRef::Planar(PlanarProfileRef::Native(group.id.clone())),
                    )
                }
            }
        } else {
            let sketch_id = crate::record_ids::neutral_sketch_id(placement);
            let Some(sketch) = find_by_sketch_id(resolution.paths.sketches, sketch_id.as_str())
            else {
                continue;
            };
            let path_resolution = resolution.paths;
            if let Some(selections) = curve_selections.as_deref() {
                let compact = selections
                    .iter()
                    .any(|selection| selection.compact_references());
                let mut selected =
                    resolve_profile_curve_regions_indexed(group, &path_resolution, &curve_index);
                if selected.is_none() {
                    selected = resolve_profile_curve_arrangement_regions_indexed(
                        group,
                        &path_resolution,
                        &curve_index,
                        scoped,
                        ArrangementReading {
                            allow_assumptions: false,
                            unions: true,
                        },
                    )?;
                }
                if selected.is_none() && !compact {
                    selected = resolve_profile_curve_arrangement_regions_indexed(
                        group,
                        &path_resolution,
                        &curve_index,
                        scoped,
                        ArrangementReading {
                            allow_assumptions: true,
                            unions: true,
                        },
                    )?;
                }
                if selected.is_none() {
                    selected = loft_open_sketch_curve_entities(
                        group,
                        stream,
                        selections,
                        sketch,
                        (&path_resolution, &curve_index),
                        resolution.linear_tolerance,
                        scoped.ctx,
                    )?
                    .map(ProfileRef::Planar);
                }
                if selected.is_none() {
                    selected = loft_section_face::resolve(
                        owner,
                        group,
                        profile.as_ref(),
                        sketch,
                        resolution,
                        scoped,
                    )?
                    .map(|(shown, loss)| {
                        losses.push(loss);
                        ProfileRef::Planar(shown)
                    });
                }
                match selected {
                    Some(selected) => {
                        resolved_profiles.insert(group.id.clone(), (selected, profile));
                    }
                    None => {
                        losses.push(section_owner(scopes, stream, group).unresolved("its Sketch",
                            &format!(
                                "its curve selections bound no unique region of the curve arrangement of Sketch {sketch_id}"
                            ),
                        ));
                        if let Ok(fallback) =
                            PlanarProfileRef::sketch_selection(sketch_id, vec![group.id.clone()])
                        {
                            resolved_profiles
                                .insert(group.id.clone(), (ProfileRef::Planar(fallback), profile));
                        }
                    }
                }
                continue;
            }
            let Some(profile) = profile.as_ref() else {
                continue;
            };
            if profile.planar_region_selection().is_some() {
                let mut selected =
                    planar_selection_regions(stream, profile, sketch, resolution, scoped)?;
                if selected.is_none() {
                    selected = loft_section_face::resolve(
                        owner,
                        group,
                        Some(profile),
                        sketch,
                        resolution,
                        scoped,
                    )?
                    .map(|(shown, loss)| {
                        losses.push(loss);
                        shown
                    });
                }
                let Some(selected) = selected else {
                    losses.push(section_owner(scopes, stream, group).unresolved(
                        "its Sketch",
                        &unresolved_region_reason(
                            stream,
                            profile,
                            sketch,
                            resolution.paths.curve_identities,
                            resolution.paths.sketch_entities,
                        ),
                    ));
                    if let Ok(fallback) =
                        PlanarProfileRef::sketch_selection(sketch_id, vec![group.id.clone()])
                    {
                        resolved_profiles.insert(
                            group.id.clone(),
                            (ProfileRef::Planar(fallback), Some(profile.clone())),
                        );
                    }
                    continue;
                };
                ProfileRef::Planar(selected)
            } else if let Some(record) = profile.text_record_index {
                let text = picked_text(record, sketch_id.clone(), resolution.paths.sketch_entities);
                if text.is_none() {
                    losses.push(section_owner(scopes, stream, group).unresolved(
                        "its Sketch",
                        &format!("Sketch {sketch_id} does not hold its text {record}"),
                    ));
                }
                let Some(selected) = text.or_else(|| {
                    PlanarProfileRef::sketch_selection(sketch_id, vec![group.id.clone()]).ok()
                }) else {
                    continue;
                };
                ProfileRef::Planar(selected)
            } else {
                ProfileRef::Planar(PlanarProfileRef::Sketch(sketch_id))
            }
        };
        if matches!(&resolved, ProfileRef::Planar(PlanarProfileRef::Native(_))) {
            continue;
        }
        resolved_profiles.insert(group.id.clone(), (resolved, profile));
    }
    losses.extend(coincident.into_inner());
    for group in groups
        .iter()
        .filter(|group| group.role() == DesignOperandRole::ROLE_0X5 && group.members().len() == 1)
    {
        let Some(stream) = native_stream(&group.id) else {
            continue;
        };
        let Some(operand) =
            resolution
                .paths
                .operands
                .sole_member(group, 0, group.members()[0].value)
        else {
            continue;
        };
        let Some(placement) = DesignSketchPlacement::sole_of_suffix(
            resolution.paths.placements,
            stream,
            operand.primary_identity,
        ) else {
            continue;
        };
        let spatial_sketch_id = crate::record_ids::neutral_spatial_sketch_id(placement);
        let Some(spatial_sketch) = find_by_sketch_id(
            resolution.paths.spatial_sketches,
            spatial_sketch_id.as_str(),
        ) else {
            continue;
        };
        let Some(curve) =
            CurveName::of_selection(stream, operand).and_then(|name| curve_index.sole(name))
        else {
            continue;
        };
        let entity = curve_index.spatial_entity_id(&spatial_sketch_id, curve);
        let profile = spatial_profile_containing_entity(spatial_sketch, &entity);
        let id = spatial_sketch_id.clone();
        let resolved = if let Some(profile) = profile {
            ProfileRef::spatial_sketch_profiles(id, vec![profile])
        } else if resolution
            .paths
            .spatial_sketch_entities
            .iter()
            .any(|candidate| *candidate.id() == entity)
        {
            ProfileRef::spatial_sketch_entities(id, vec![entity])
        } else {
            let operand_id = operand.id.clone();
            ProfileRef::spatial_sketch_selection(id, vec![operand_id])
        };
        let resolved = match resolved {
            Ok(profile) => profile,
            Err(_) => ProfileRef::Planar(PlanarProfileRef::Native(group.id.clone())),
        };
        resolved_profiles.insert(group.id.clone(), (resolved, None));
    }
    for revolution in revolutions {
        if let Some((profile, operand)) = resolved_revolve_profiles.get_mut(&revolution.group) {
            let group = groups.iter().find(|group| {
                group.id == revolution.group && group.role() == DesignOperandRole::PROFILE
            });
            if let (
                ProfileRef::Planar(
                    PlanarProfileRef::Native(_) | PlanarProfileRef::SketchSelection { .. },
                ),
                Some(group),
            ) = (&*profile, group)
            {
                if let Some((own, assumed)) = own_ring_group_profile(
                    group,
                    operand.as_ref(),
                    &crate::record_ids::neutral_feature_id(revolution.scope),
                    &resolution.paths,
                    scoped,
                )? {
                    *profile = ProfileRef::Planar(own);
                    if !assumed.is_empty() {
                        inferred.insert(revolution.group.clone());
                    }
                    losses.extend(assumed);
                }
            }
            if let Some((shown, loss)) =
                turned_profile::read(revolution, profile, resolution, scoped)?
            {
                *profile = ProfileRef::Planar(shown);
                inferred.insert(revolution.group.clone());
                losses.push(loss);
            }
            if let (
                ProfileRef::Planar(
                    PlanarProfileRef::Native(_) | PlanarProfileRef::SketchSelection { .. },
                ),
                Some(group),
            ) = (&*profile, group)
            {
                if let Some((selected, assumed)) = stale_ring_group_profile(
                    group,
                    operand.as_ref(),
                    &crate::record_ids::neutral_feature_id(revolution.scope),
                    &resolution.paths,
                    scoped,
                    &curve_index,
                )? {
                    *profile = ProfileRef::Planar(selected);
                    inferred.insert(revolution.group.clone());
                    losses.extend(assumed);
                }
            }
            if let Some(reason) =
                unresolved_group_reason(revolution.scope, profile, operand.as_ref(), resolution)
            {
                let feature_id = crate::record_ids::neutral_feature_id(revolution.scope);
                losses.push(
                    crate::loss::F3dLossCode::FeatureProfileRegionUnresolved
                        .note(format!(
                            "Feature {feature_id} keeps its profile as {reason}."
                        ))
                        .with_entity(feature_id.as_str()),
                );
            }
            revolution.profile = Some(profile.clone());
            revolution.inferred = inferred.contains(&revolution.group);
        }
    }
    let mut profiles = HashMap::new();
    let mut loft_sections = HashMap::new();
    for group in groups {
        let resolved = match resolved_profiles.remove(&group.id) {
            Some((resolved_ref, profile)) => {
                let is_planar_fallback = matches!(
                    &resolved_ref,
                    ProfileRef::Planar(PlanarProfileRef::SketchSelection { .. })
                );
                if let Some(stream) = native_stream(&group.id) {
                    if requested_loft_profiles.contains(&(Some(stream), group.scope_record_index)) {
                        loft_sections.insert(
                            (
                                stream.to_owned(),
                                group.scope_record_index,
                                group.record_index,
                            ),
                            resolved_ref.clone(),
                        );
                    }
                    if !is_planar_fallback {
                        if let (ProfileRef::Planar(planar), Some(profile)) =
                            (&resolved_ref, profile.as_ref())
                        {
                            profiles
                                .insert((stream.to_owned(), profile.record_index), planar.clone());
                        }
                    }
                }
                if is_planar_fallback {
                    resolved_revolve_profiles
                        .remove(&group.id)
                        .and_then(|(_, profile)| profile)
                } else {
                    profile
                }
            }
            None => resolved_revolve_profiles
                .remove(&group.id)
                .and_then(|(_, profile)| profile),
        };
        if let Some(profile) = resolved {
            losses.extend(profile_flags_assumption_loss(&profile));
            losses.extend(profile_member_kind_assumption_loss(&profile));
            group.sketch_profile = Some(profile);
        }
    }
    Ok(BoundSketchSelections {
        losses,
        profiles,
        loft_sections,
    })
}

fn loft_curve_selections<'a>(
    group: &DesignConstructionOperandGroup,
    profile_curves: &'a [cadmpeg_f3d_native::records::topology::entity_selection::DesignProfileCurveSelection],
) -> Option<
    Vec<&'a cadmpeg_f3d_native::records::topology::entity_selection::DesignProfileCurveSelection>,
> {
    if group.members().is_empty() {
        return None;
    }
    stored_rings::member_selections(group, profile_curves)
}

fn loft_spatial_section(
    stream: &str,
    group: &DesignConstructionOperandGroup,
    placement: &DesignSketchPlacement,
    profile: Option<&DesignSketchProfileOperand>,
    curve_selections: Option<
        &[&cadmpeg_f3d_native::records::topology::entity_selection::DesignProfileCurveSelection],
    >,
    spatial_sketch: &crate::design::sketches::SpatialSketch,
    (resolution, index): (&SketchProfileResolution<'_>, &SketchCurveIndex<'_>),
) -> Result<crate::design::profiles::ProfileRef, String> {
    use crate::design::profiles::ProfileRef;

    let id = spatial_sketch.id.clone();
    if let Some(profile) = profile {
        if let Some(profiles) = resolved_spatial_sketch_profile_regions_indexed(
            stream,
            profile,
            spatial_sketch,
            resolution,
            index,
        ) {
            if profiles.len() == 1 {
                return ProfileRef::spatial_sketch_profiles(id, profiles).map_err(str::to_owned);
            }
            return Err(format!(
                "its spatial selection names {} loops, which cannot be lowered as a single ordered boundary without loop grouping",
                profiles.len()
            ));
        }
        if let Some(selection) = &profile.region_selection {
            if selection.regions.iter().any(|region| region.hole) {
                return Err(
                    "its selection includes a hole loop in a spatial Sketch, which has no neutral spatial-region pick"
                        .to_owned(),
                );
            }
            if selection.regions.len() == 1 && !selection.regions[0].has_extended_incidence() {
                let owner_reference = u32::try_from(profile.entity_id.suffix())
                    .map_err(|_| "its sketch owner suffix overflows".to_owned())?;
                let mut entities = Vec::with_capacity(selection.regions[0].members.len());
                for member in &selection.regions[0].members {
                    let Some(entity) = sole_member_curve_indexed(
                        stream,
                        owner_reference,
                        member,
                        spatial_sketch,
                        index,
                        resolution.paths.spatial_sketch_entities,
                    ) else {
                        return Err(
                            "its members name no unique curve of the spatial Sketch".to_owned()
                        );
                    };
                    entities.push(entity.id().clone());
                }
                return ProfileRef::spatial_sketch_entities(id, entities).map_err(str::to_owned);
            }
            return Err(format!(
                "its selection in spatial Sketch {} matches no single unambiguous boundary",
                spatial_sketch.id
            ));
        }
        return Err(format!(
            "it names whole spatial Sketch {} without a single unambiguous profile loop",
            spatial_sketch.id
        ));
    }
    let Some(selections) = curve_selections else {
        return Err("it carries neither a profile operand nor curve selections".to_owned());
    };
    let owner_reference = u32::try_from(placement.entity_id.suffix())
        .map_err(|_| "its sketch placement suffix overflows".to_owned())?;
    let mut entities = Vec::new();
    for selection in selections {
        if selection.reference_lost() {
            return Err("its curve selection carries a lost profile reference".to_owned());
        }
        for region in selection.regions() {
            let [loop_] = region.as_slice() else {
                return Err(
                    "its spatial curve selection includes a hole or multiple loops, which has no neutral spatial-region pick"
                        .to_owned(),
                );
            };
            if !loop_.outer {
                return Err("its spatial curve selection is not an outer loop".to_owned());
            }
            for entry in &loop_.entries {
                let name = CurveName::of_entry(
                    stream,
                    owner_reference,
                    entry.primary_id,
                    entry.secondary_id,
                );
                let Some(entity) = sole_named_curve_indexed(
                    name,
                    spatial_sketch,
                    index,
                    resolution.paths.spatial_sketch_entities,
                ) else {
                    return Err(format!(
                        "its curve selection names no unique solved entity for spatial curve identity {} in spatial Sketch {}",
                        entry.primary_id, spatial_sketch.id
                    ));
                };
                entities.push(entity.id().clone());
            }
        }
    }
    if entities.is_empty() {
        return Err(format!(
            "group {} selects no curves in spatial Sketch {}",
            group.id, spatial_sketch.id
        ));
    }
    ProfileRef::spatial_sketch_entities(id, entities).map_err(str::to_owned)
}

/// `section`, unless it states curves of a spatial Sketch that are not one
/// closed curve and form no single chain by their ends.
fn forms_one_chain(
    section: crate::design::profiles::ProfileRef,
    resolution: &SketchProfileResolution<'_>,
    ctx: &DecodeContext<'_>,
) -> Result<Result<crate::design::profiles::ProfileRef, String>, CodecError> {
    let crate::design::profiles::ProfileRef::SpatialSketchEntities { sketch, entities } = &section
    else {
        return Ok(Ok(section));
    };
    let curves: Option<Vec<_>> = entities
        .as_slice()
        .iter()
        .map(|id| {
            let held = resolution.paths.spatial_sketch_entities.iter();
            sole(held.filter(|held| held.sketch == *sketch && held.id() == id))
                .map(|curve| &curve.geometry)
        })
        .collect();
    let one = match curves.as_deref() {
        None => false,
        Some(
            [SpatialSketchGeometry::Circle { .. }
            | SpatialSketchGeometry::Ellipse { range: None, .. }],
        ) => true,
        Some([SpatialSketchGeometry::Nurbs { curve }]) if curve.periodic() => true,
        Some(curves) => curves
            .iter()
            .map(|curve| spatial_sketch_entity_endpoints(ctx, curve))
            .collect::<Result<Option<Vec<_>>, _>>()?
            .is_some_and(|ends| sole_chain::<_, 3>(&ends, resolution.linear_tolerance).is_some()),
    };
    Ok(if one {
        Ok(section)
    } else {
        Err(format!(
            "its curves in spatial Sketch {sketch} form no single chain"
        ))
    })
}

fn loft_open_sketch_curve_entities(
    group: &DesignConstructionOperandGroup,
    stream: &str,
    selections: &[&cadmpeg_f3d_native::records::topology::entity_selection::DesignProfileCurveSelection],
    sketch: &crate::design::sketches::Sketch,
    (resolution, index): (&EntitySelectionPathResolution<'_>, &SketchCurveIndex<'_>),
    linear_tolerance: f64,
    ctx: &DecodeContext<'_>,
) -> Result<Option<crate::design::profiles::PlanarProfileRef>, CodecError> {
    if selections.iter().any(|selection| {
        selection.reference_lost()
            || selection
                .regions()
                .any(|loops| !matches!(loops.as_slice(), [loop_] if loop_.outer))
    }) {
        return Ok(None);
    }
    let Some((sketch_id, curves)) =
        profile_curve_selection_curves_indexed(group, stream, resolution, index, false)
    else {
        return Ok(None);
    };
    if sketch_id != sketch.id || curves.is_empty() {
        return Ok(None);
    }
    let mut ends = Vec::with_capacity(curves.len());
    for curve_id in &curves {
        let Some(entity) = resolution
            .sketch_entities
            .iter()
            .find(|entity| entity.sketch == sketch.id && entity.id() == curve_id)
        else {
            return Ok(None);
        };
        let Some(held) = sketch_entity_endpoints(entity, ctx)? else {
            return Ok(None);
        };
        ends.push(held);
    }
    Ok(matches!(
        sole_chain::<_, 2>(&ends, linear_tolerance),
        Some(Chain::Open(_))
    )
    .then(|| crate::design::profiles::PlanarProfileRef::sketch_entities(sketch_id, curves).ok())
    .flatten())
}

/// The one chain that curves with these `ends` form. `None` when they part or
/// branch.
fn sole_chain<P: Copy + Into<[f64; N]>, const N: usize>(
    ends: &[[P; 2]],
    linear_tolerance: f64,
) -> Option<Chain> {
    const DEFAULT_ENDPOINT_TOLERANCE_CM: f64 = 1.0e-7;
    let tolerance = if linear_tolerance.is_finite() && linear_tolerance > 0.0 {
        linear_tolerance
    } else {
        DEFAULT_ENDPOINT_TOLERANCE_CM
    };
    let joints = PointGrid::<P, N>::of(tolerance, ends.iter().flatten().copied()).joints();
    let ends: Vec<_> = joints
        .chunks_exact(2)
        .map(|ends| [ends[0], ends[1]])
        .collect();
    sole(chains(&ends).into_iter()).filter(|chain| !matches!(chain, Chain::Branched(_)))
}

fn section_owner(
    scopes: &[DesignParameterScope],
    stream: &str,
    group: &DesignConstructionOperandGroup,
) -> SectionOwner {
    let feature = scope_of_record(scopes, stream, group.scope_record_index)
        .map(crate::record_ids::neutral_feature_id);
    let text = match &feature {
        Some(feature) => format!(
            "Feature {feature} keeps the profile of its section group {}",
            group.record_index
        ),
        None => format!("Loft section group {} keeps its profile", group.id),
    };
    SectionOwner { feature, text }
}

/// The owner of a loft section whose profile stays native.
struct SectionOwner {
    feature: Option<cadmpeg_ir::design::ids::FeatureId>,
    text: String,
}

impl SectionOwner {
    fn unresolved(&self, place: &str, reason: &str) -> cadmpeg_ir::report::loss::LossNote {
        let note = crate::loss::F3dLossCode::FeatureProfileRegionUnresolved.note(format!(
            "{} as a native pick within {place}: {reason}.",
            self.text
        ));
        match &self.feature {
            Some(feature) => note.with_entity(feature.as_str()),
            None => note,
        }
    }
}

fn planar_selection_regions(
    stream: &str,
    profile: &DesignSketchProfileOperand,
    sketch: &crate::design::sketches::Sketch,
    resolution: &SketchProfileResolution<'_>,
    scoped: ScopedExtrudeProfileResolution<'_>,
) -> Result<Option<crate::design::profiles::PlanarProfileRef>, CodecError> {
    let flagged = ellipse_rings::stated_regions(
        stream,
        profile,
        sketch,
        resolution.paths.curve_identities,
        resolution.paths.sketch_entities,
        resolution.linear_tolerance,
    )
    .and_then(|regions| {
        crate::design::profiles::PlanarProfileRef::sketch_regions(sketch.id.clone(), regions).ok()
    });
    if flagged.is_some() {
        return Ok(flagged);
    }
    region_members::resolve(
        stream,
        profile,
        sketch,
        resolution.paths.curve_identities,
        resolution.paths.sketch_entities,
        scoped,
        region_members::Reading::STATED,
    )
}

/// The scope `record` of `stream`.
fn scope_of_record<'a>(
    scopes: &'a [DesignParameterScope],
    stream: &str,
    record: u32,
) -> Option<&'a DesignParameterScope> {
    scopes
        .iter()
        .find(|scope| scope.record_index == record && native_stream(&scope.id) == Some(stream))
}

/// The owner of the selection of `group` that a loss names: the feature of
/// `scope`, or the group where no scope is known.
fn selection_owner(
    scope: Option<&DesignParameterScope>,
    group: &DesignConstructionOperandGroup,
) -> String {
    scope.map_or_else(
        || format!("Profile group {}", group.id),
        |scope| format!("Feature {}", crate::record_ids::neutral_feature_id(scope)),
    )
}

/// One planar sketch-profile operand that a scope or a carrier holds.
struct PlanarSelectionOperand<'a> {
    stream: &'a str,
    /// The description of the operand and its holder.
    description: String,
    /// The owner of the selection that a loss names: a feature where the scope
    /// is known.
    owner: String,
    scope: Option<&'a DesignParameterScope>,
    operand: &'a DesignSketchProfileOperand,
}

impl<'a> PlanarSelectionOperand<'a> {
    fn new(
        stream: &'a str,
        description: String,
        scope: Option<&'a DesignParameterScope>,
        operand: &'a DesignSketchProfileOperand,
    ) -> Self {
        let owner = scope.map_or_else(
            || description.clone(),
            |scope| format!("Feature {}", crate::record_ids::neutral_feature_id(scope)),
        );
        Self {
            stream,
            description,
            owner,
            scope,
            operand,
        }
    }
}

/// Resolve the region selection of one planar sketch-profile operand and insert
/// it into `bound`, recording a loss note under its description when the
/// region selection matches no unique sketch region.
fn bind_planar_selection_operand(
    item: &PlanarSelectionOperand<'_>,
    resolution: &SketchProfileResolution<'_>,
    scoped: ScopedExtrudeProfileResolution<'_>,
    bound: &mut BoundSketchSelections,
) -> Result<(), CodecError> {
    let PlanarSelectionOperand {
        stream,
        description,
        owner,
        scope,
        operand,
    } = item;
    if operand.planar_region_selection().is_none() {
        return Ok(());
    }
    let Some(placement) = DesignSketchPlacement::sole_of_sketch(
        resolution.paths.placements,
        stream,
        &operand.entity_id,
    ) else {
        return Ok(());
    };
    let sketch_id = crate::record_ids::neutral_sketch_id(placement);
    let Some(sketch) = find_by_sketch_id(resolution.paths.sketches, sketch_id.as_str()) else {
        return Ok(());
    };
    let coincident = RefCell::new(Vec::new());
    let selection = scoped
        .profile_work
        .open_selection(owner.clone(), &coincident);
    let mut selected = planar_selection_regions(stream, operand, sketch, resolution, scoped)?;
    drop(selection);
    bound.losses.extend(coincident.into_inner());
    let feature = scope.map(crate::record_ids::neutral_feature_id);
    let is_sweep = scope.is_some_and(|scope| {
        scope.kind() == cadmpeg_f3d_native::records::feature::scope::DesignFeatureKind::Sweep
    });
    if let Some(feature) = feature.as_ref().filter(|_| is_sweep && selected.is_none()) {
        let own = own_ring_reading(feature, scoped, |isolated, coincident| {
            own_rings::resolve_operand(stream, operand, &resolution.paths, isolated, coincident)
        })?;
        if let Some((own, assumed)) = own {
            bound.losses.extend(assumed);
            selected = Some(own);
        } else if let Some((shown, assumed)) = stale_ring_reading(feature, scoped, |isolated| {
            absent_curves::from_operand_rings(stream, operand, &resolution.paths, isolated)
        })? {
            bound.losses.extend(assumed);
            selected = Some(shown);
        }
    }
    match selected {
        Some(selected) => {
            bound
                .profiles
                .insert(((*stream).to_owned(), operand.record_index), selected);
        }
        None => {
            let loss = crate::loss::F3dLossCode::FeatureProfileRegionUnresolved.note(format!(
                "{description} keeps its profile as a native pick within its Sketch: {}.",
                unresolved_region_reason(
                    stream,
                    operand,
                    sketch,
                    resolution.paths.curve_identities,
                    resolution.paths.sketch_entities,
                )
            ));
            bound.losses.push(match &feature {
                Some(feature) => loss.with_entity(feature.as_str()),
                None => loss,
            });
        }
    }
    Ok(())
}

/// Bind the selection of each operand in `items`, in order.
fn bind_planar_selection_operands(
    ctx: &DecodeContext<'_>,
    profile_work: &ProfileGeometryWork,
    items: &[PlanarSelectionOperand<'_>],
    resolution: &SketchProfileResolution<'_>,
) -> Result<BoundSketchSelections, CodecError> {
    let mut bound = BoundSketchSelections {
        losses: Vec::new(),
        profiles: HashMap::new(),
        loft_sections: HashMap::new(),
    };
    let results = profile_work.fork_prefix(ctx, items, |local_ctx, local, item| {
        let scoped = ScopedExtrudeProfileResolution {
            entities: resolution.paths.sketch_entities,
            spatial_entities: resolution.paths.spatial_sketch_entities,
            histories: &[],
            linear_tolerance: resolution.linear_tolerance,
            angular_tolerance: resolution.angular_tolerance,
            profile_work: local,
            ctx: local_ctx,
        };
        let mut item_bound = BoundSketchSelections {
            losses: Vec::new(),
            profiles: HashMap::new(),
            loft_sections: HashMap::new(),
        };
        bind_planar_selection_operand(item, resolution, scoped, &mut item_bound).ok()?;
        Some(item_bound)
    });
    let done = results.len();
    for item_bound in results {
        bound.losses.extend(item_bound.losses);
        bound.profiles.extend(item_bound.profiles);
        bound.loft_sections.extend(item_bound.loft_sections);
    }
    let scoped = ScopedExtrudeProfileResolution {
        entities: resolution.paths.sketch_entities,
        spatial_entities: resolution.paths.spatial_sketch_entities,
        histories: &[],
        linear_tolerance: resolution.linear_tolerance,
        angular_tolerance: resolution.angular_tolerance,
        profile_work,
        ctx,
    };
    for item in &items[done..] {
        bind_planar_selection_operand(item, resolution, scoped, &mut bound)?;
    }
    // Several operands of one feature give one loss.
    let mut losses = Vec::new();
    for loss in bound.losses {
        if !losses.contains(&loss) {
            losses.push(loss);
        }
    }
    bound.losses = losses;
    Ok(bound)
}

/// Resolve the region selection of each sketch-profile operand that the
/// source pairs of a sheet-metal Face carrier hold. The map holds the
/// regions of each resolved operand by stream and record index; a loss names
/// each operand that stays a native pick and why.
pub(crate) fn bind_face_source_profiles(
    ctx: &DecodeContext<'_>,
    profile_work: &ProfileGeometryWork,
    faces: &[cadmpeg_f3d_native::records::topology::face::DesignFaceSourceGroup],
    scopes: &[DesignParameterScope],
    resolution: &SketchProfileResolution<'_>,
) -> Result<BoundSketchSelections, CodecError> {
    let mut items = Vec::new();
    for face in faces {
        let Some(stream) = native_stream(&face.id) else {
            continue;
        };
        for operand in face.source_profiles.iter().flatten() {
            let description = format!(
                "Face source profile {} of {}",
                operand.record_index, face.id
            );
            let scope = scope_of_record(scopes, stream, face.scope_record_index);
            items.push(PlanarSelectionOperand::new(
                stream,
                description,
                scope,
                operand,
            ));
        }
    }
    let mut bound = bind_planar_selection_operands(ctx, profile_work, &items, resolution)?;
    bound.losses.extend(
        items
            .iter()
            .filter_map(|item| profile_member_kind_assumption_loss(item.operand)),
    );
    Ok(bound)
}

/// The features whose sketch profile their scope record holds.
#[derive(Clone, Copy)]
pub(crate) enum ScopeProfile {
    SheetMetal,
    Sweep,
}

pub(crate) fn bind_scope_sketch_profiles(
    ctx: &DecodeContext<'_>,
    profile_work: &ProfileGeometryWork,
    (scopes, groups): (&[DesignParameterScope], &[DesignConstructionOperandGroup]),
    resolution: &SketchProfileResolution<'_>,
    features: ScopeProfile,
) -> Result<BoundSketchSelections, CodecError> {
    use cadmpeg_f3d_native::records::feature::scope::DesignFeatureKind;

    let label = match features {
        ScopeProfile::SheetMetal => "Sheet-metal profile",
        ScopeProfile::Sweep => "Sweep profile",
    };
    let include_scope = |scope: &DesignParameterScope| match features {
        ScopeProfile::SheetMetal => matches!(
            scope.kind(),
            DesignFeatureKind::BaseFlange | DesignFeatureKind::ContourFlange
        ),
        ScopeProfile::Sweep => scope.kind() == DesignFeatureKind::Sweep,
    };
    let mut items = Vec::new();
    let scope_groups = ScopeGroups::of(groups);
    for scope in scopes.iter().filter(|scope| include_scope(scope)) {
        let Some(stream) = native_stream(&scope.id) else {
            continue;
        };
        let mut seen = FastSet::default();
        let group_profiles = scope_groups
            .of_scope(scope)
            .iter()
            .filter(|group| group.role() == DesignOperandRole::PROFILE)
            .filter_map(|group| group.sketch_profile.as_ref());
        let operand = match features {
            ScopeProfile::SheetMetal => scope.base_flange_profile(),
            ScopeProfile::Sweep => scope.sweep_profile(),
        };
        for operand in operand.into_iter().chain(group_profiles) {
            if !seen.insert(operand.record_index) {
                continue;
            }
            let description = format!("{label} {} of {}", operand.record_index, scope.id);
            items.push(PlanarSelectionOperand::new(
                stream,
                description,
                Some(scope),
                operand,
            ));
        }
    }
    let mut bound = bind_planar_selection_operands(ctx, profile_work, &items, resolution)?;
    if matches!(features, ScopeProfile::Sweep) {
        let scoped = ScopedExtrudeProfileResolution {
            entities: resolution.paths.sketch_entities,
            spatial_entities: resolution.paths.spatial_sketch_entities,
            histories: &[],
            linear_tolerance: resolution.linear_tolerance,
            angular_tolerance: resolution.angular_tolerance,
            profile_work,
            ctx,
        };
        sweep_curves::bind(scopes, groups, resolution, scoped, &mut bound)?;
        sweep_spatial::bind(ctx, scopes, groups, resolution, &mut bound)?;
    }
    Ok(bound)
}

pub(crate) fn bind_sketch_selections_parallel(
    ctx: &DecodeContext<'_>,
    profile_work: &ProfileGeometryWork,
    scan: &ContainerScan,
    (groups, headers, face_sources): (
        &mut [DesignConstructionOperandGroup],
        &OperandHeaderIndex,
        &[cadmpeg_f3d_native::records::topology::face::DesignFaceSourceGroup],
    ),
    resolution: &SketchProfileResolution<'_>,
    (scopes, revolutions): (&[DesignParameterScope], &mut [Revolution<'_>]),
) -> Result<BoundSketchSelections, CodecError> {
    let workers = cadmpeg_core::parallelism();
    let mut merged = BoundSketchSelections {
        losses: Vec::new(),
        profiles: HashMap::new(),
        loft_sections: HashMap::new(),
    };
    let merge_into = |target: &mut BoundSketchSelections, part: BoundSketchSelections| {
        target.losses.extend(part.losses);
        target.profiles.extend(part.profiles);
        target.loft_sections.extend(part.loft_sections);
    };

    let (b0, b1, b2, b3) = profile_work.sharing_arrangements(
        resolution.paths.sketches,
        resolution.paths.sketch_entities,
        || -> Result<_, CodecError> {
            // Pair 1: [0] loft/revolve (mutable) alongside [1] face sources (read-only).
            let (mut b0, mut b1) = (None, None);
            if workers > 1 && !face_sources.is_empty() {
                if let Some(forks) = profile_work.forks(2) {
                    let (mut face_forks, beside_fork) = ctx.fork_each_beside(
                        2,
                        &[()],
                        |local_ctx, ()| {
                            let local = forks.local();
                            let bound = bind_face_source_profiles(
                                local_ctx,
                                &local,
                                face_sources,
                                scopes,
                                resolution,
                            )
                            .ok()?;
                            Some((bound, local.completed(&forks)?))
                        },
                        Some(|beside_ctx: &DecodeContext<'_>| {
                            let local = forks.local();
                            let bound = bind_loft_and_revolve_sketch_selections(
                                beside_ctx,
                                &local,
                                scan,
                                groups,
                                headers,
                                resolution,
                                (scopes, revolutions),
                            )
                            .ok()?;
                            Some((bound, local.completed(&forks)?))
                        }),
                    );
                    if let Some(beside) = beside_fork {
                        b0 = profile_work.commit_fork(ctx, Some(beside));
                        b1 = profile_work.commit_fork(ctx, face_forks.pop());
                    }
                }
            }
            let b0 = match b0 {
                Some(b0) => b0,
                None => bind_loft_and_revolve_sketch_selections(
                    ctx,
                    profile_work,
                    scan,
                    groups,
                    headers,
                    resolution,
                    (scopes, revolutions),
                )?,
            };
            let b1 = match b1 {
                Some(b1) => b1,
                None => {
                    bind_face_source_profiles(ctx, profile_work, face_sources, scopes, resolution)?
                }
            };

            // Pair 2: [2] sheet metal (read-only) alongside [3] sweep (read-only).
            let kinds = [ScopeProfile::SheetMetal, ScopeProfile::Sweep];
            let bind = |ctx: &DecodeContext<'_>, work: &ProfileGeometryWork, features| {
                bind_scope_sketch_profiles(ctx, work, (scopes, groups), resolution, features)
            };
            let forks = if workers > 1 {
                profile_work.forks(2)
            } else {
                None
            };
            let mut results = forks
                .map_or_else(Vec::new, |forks| {
                    ctx.fork_each(2, &kinds, |local_ctx, &features| {
                        let local = forks.local();
                        let bound = bind(local_ctx, &local, features).ok()?;
                        Some((bound, local.completed(&forks)?))
                    })
                })
                .into_iter();
            let mut settled = |features| match profile_work.commit_fork(ctx, results.next()) {
                Some(bound) => Ok(bound),
                None => bind(ctx, profile_work, features),
            };
            let b2 = settled(ScopeProfile::SheetMetal)?;
            let b3 = settled(ScopeProfile::Sweep)?;

            Ok((b0, b1, b2, b3))
        },
    )?;

    for bound in [b0, b1, b2, b3] {
        merge_into(&mut merged, bound);
    }
    Ok(merged)
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod numerical_range_tests;

#[cfg(test)]
mod prh16b_tests {
    use super::*;
    use cadmpeg_f3d_native::records::decal::DesignRecordHeader;

    #[test]
    fn parallel_profile_select_passes_match_serial_order_and_work_budget() {
        let archive = crate::test_support::zip_fixture::manifest_archive(&[]);
        let mut groups_par = Vec::<DesignConstructionOperandGroup>::new();
        let mut groups_ser = Vec::<DesignConstructionOperandGroup>::new();
        let mut revs_par = Vec::<Revolution<'_>>::new();
        let mut revs_ser = Vec::<Revolution<'_>>::new();
        let headers = Vec::<DesignRecordHeader>::new();
        let header_index =
            crate::design::decode::operands::face_sources::indexed_operand_headers(&headers);
        let face_sources =
            Vec::<cadmpeg_f3d_native::records::topology::face::DesignFaceSourceGroup>::new();
        let scopes = Vec::<DesignParameterScope>::new();
        let profile_curves = Vec::new();
        let entities = Vec::new();
        let entity_selection_operands = Vec::new();
        let placements = Vec::new();
        let curve_identities = Vec::new();
        let sketches = Vec::new();
        let sketch_entities = Vec::new();
        let spatial_sketches = Vec::new();
        let spatial_sketch_entities = Vec::new();
        let resolution = SketchProfileResolution {
            entities: &entities,
            histories: &[],
            scope_histories: &ScopeHistories::default(),
            linear_tolerance: 1.0e-6,
            angular_tolerance: 1.0e-6,
            paths: EntitySelectionPathResolution {
                profile_curves: &profile_curves,
                operands: &Operands::of(&entity_selection_operands),
                placements: &placements,
                curve_identities: &curve_identities,
                sketches: &sketches,
                sketch_entities: &sketch_entities,
                spatial_sketches: &spatial_sketches,
                spatial_sketch_entities: &spatial_sketch_entities,
            },
        };
        let (par_out, par_rem, ser_out, ser_rem) =
            crate::test_support::zip_fixture::with_scan(&archive, |scan| {
                let (par_out, par_rem) = crate::test_support::with_decode_context(|ctx| {
                    let work = ProfileGeometryWork::new();
                    let out = bind_sketch_selections_parallel(
                        ctx,
                        &work,
                        scan,
                        (&mut groups_par, &header_index, &face_sources),
                        &resolution,
                        (&scopes, &mut revs_par),
                    )
                    .unwrap();
                    (out, work.inferred_counts())
                });
                let (ser_out, ser_rem) = crate::test_support::with_decode_context(|ctx| {
                    let work = ProfileGeometryWork::new();
                    let mut losses = Vec::new();
                    let mut profiles = HashMap::new();
                    let mut loft_sections = HashMap::new();
                    for bound in [
                        bind_loft_and_revolve_sketch_selections(
                            ctx,
                            &work,
                            scan,
                            &mut groups_ser,
                            &header_index,
                            &resolution,
                            (&scopes, &mut revs_ser),
                        )
                        .unwrap(),
                        bind_face_source_profiles(ctx, &work, &face_sources, &scopes, &resolution)
                            .unwrap(),
                        bind_scope_sketch_profiles(
                            ctx,
                            &work,
                            (&scopes, &groups_ser),
                            &resolution,
                            ScopeProfile::SheetMetal,
                        )
                        .unwrap(),
                        bind_scope_sketch_profiles(
                            ctx,
                            &work,
                            (&scopes, &groups_ser),
                            &resolution,
                            ScopeProfile::Sweep,
                        )
                        .unwrap(),
                    ] {
                        losses.extend(bound.losses);
                        profiles.extend(bound.profiles);
                        loft_sections.extend(bound.loft_sections);
                    }
                    (
                        BoundSketchSelections {
                            losses,
                            profiles,
                            loft_sections,
                        },
                        work.inferred_counts(),
                    )
                });
                (par_out, par_rem, ser_out, ser_rem)
            });
        assert_eq!(par_out.losses, ser_out.losses);
        assert_eq!(par_out.profiles, ser_out.profiles);
        assert_eq!(par_out.loft_sections, ser_out.loft_sections);
        assert_eq!(par_rem, ser_rem);
    }
}
