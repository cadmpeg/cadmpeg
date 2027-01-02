// SPDX-License-Identifier: Apache-2.0
//! Reconcile planar Extrude termination recipes with their stored caps.

use crate::design::scope_histories::ScopeHistories;
use crate::design::sketches::{Sketch, SketchFrame};
use std::collections::{BTreeSet, HashMap, HashSet};
use std::sync::Arc;

use crate::design::face_resolve::FaceSelection;
use cadmpeg_core::decode::{BudgetExhausted, WorkBudget};
use cadmpeg_core::parallelism::Schedule;
use cadmpeg_core::CodecError;
use cadmpeg_f3d_native::history_records::fast_map::{FastMap, FastSet};
use cadmpeg_f3d_native::ids::native_stream;
use cadmpeg_ir::design::ids::SketchId;
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::UnitVector3;
use cadmpeg_ir::topology::parallel;

use super::extrude_face_offset::along_face;
use super::face_operand_history::{FaceNames, OwnNameFace};
use super::face_recipe::{own_name::named_faces, FaceRecipeIndex, MAX_FACE_RECIPE_MATCH_WORK};
use super::topology_rows::FacePlanes;
use crate::design::decode::operands::limit_places::LimitPlaces;
use crate::design::extrude_travel::{TravelEnd, TravelSides, TravelStart};
use crate::design::extrusions::Extrusion;
use crate::design::profiles::ProfileRef;
use crate::design::scope_members::{OperandPlaces, Operands};
use cadmpeg_f3d_native::history_records::{
    AsmDeltaState, AsmHistoricalPlane, AsmHistoricalTopology, AsmHistory,
};
use cadmpeg_f3d_native::records::feature::scope_layout::sole;
use cadmpeg_f3d_native::records::topology::{
    construction::DesignConstructionOperandGroup, face::DesignFaceOperand,
};

pub(crate) struct Inputs<'a> {
    pub(crate) groups: &'a [DesignConstructionOperandGroup],
    pub(crate) places: &'a HashMap<String, LimitPlaces>,
    pub(crate) operands: &'a mut [DesignFaceOperand],
    pub(crate) own_names: &'a mut Vec<OwnNameFace>,
    pub(crate) histories: &'a [AsmHistory],
    pub(crate) scope_histories: &'a ScopeHistories,
    pub(crate) linear_tolerance: f64,
    pub(crate) angular_tolerance: f64,
    pub(crate) state_indexes: Option<&'a super::state_index::StateIndexStore>,
}

pub(crate) mod absent_sketch;
pub(crate) mod across_travel;
pub(crate) mod cached_profile;

pub(crate) type Targets = HashMap<String, Target>;

#[derive(Debug, PartialEq)]
pub(crate) struct Target {
    pub(crate) group: String,
    pub(crate) face: Option<(i64, i64)>,
}

pub(crate) fn bind(
    extrusions: &[Extrusion<'_>],
    sketches: &[Sketch],
    normals: &across_travel::ProfileNormals,
    input: &mut Inputs<'_>,
) -> Result<(Targets, Vec<LossNote>), CodecError> {
    if extrusions.is_empty() {
        return Ok((Targets::new(), Vec::new()));
    }
    let operand_places = OperandPlaces::of(input.operands);
    let mut sketches_by_id = FastMap::<&SketchId, SketchFrame>::default();
    for sketch in sketches {
        sketches_by_id.entry(&sketch.id).or_insert(sketch.frame);
    }
    let mut groups_by_id = FastMap::<&str, Option<usize>>::default();
    for (idx, group) in input.groups.iter().enumerate() {
        cadmpeg_core::decode::insert_unique(&mut groups_by_id, group.id.as_str(), idx);
    }
    let mut operand_by_member = FastMap::<(Option<&str>, u32, u32, u32), Option<usize>>::default();
    for (idx, operand) in input.operands.iter().enumerate() {
        let Some(group_record_index) = operand.group_record_index() else {
            continue;
        };
        let stream = native_stream(&operand.id);
        cadmpeg_core::decode::insert_unique(
            &mut operand_by_member,
            (
                stream,
                operand.scope_record_index,
                group_record_index,
                operand.record_index(),
            ),
            idx,
        );
    }

    let mut candidates = Vec::<Candidate<'_>>::new();
    let mut topo_keys = Vec::<(usize, usize)>::new();
    let mut topo_index = FastMap::<(usize, usize), usize>::default();
    for (ext_idx, extrusion) in extrusions.iter().enumerate() {
        let TravelSides::One(TravelEnd::Faces {
            group: native,
            offset,
        }) = &extrusion.travel.sides
        else {
            continue;
        };
        if other_component::is_elsewhere(native, input.places) {
            continue;
        }
        let Some(state) = super::face_selections::extrude_selection_state(
            extrusion.scope,
            input.scope_histories.of(&extrusion.scope.id),
            input.histories,
        ) else {
            continue;
        };
        let history = &input.histories[state.history];
        let current = &history.states()[state.state];
        let previous = &history.states()[state.previous];
        let Some(changed) = changed_faces(history, current, previous) else {
            continue;
        };
        let prev_key = (state.history, state.previous);
        let prev_slot = *topo_index.entry(prev_key).or_insert_with(|| {
            let slot = topo_keys.len();
            topo_keys.push(prev_key);
            slot
        });
        let curr_key = (state.history, state.state);
        let curr_slot = *topo_index.entry(curr_key).or_insert_with(|| {
            let slot = topo_keys.len();
            topo_keys.push(curr_key);
            slot
        });
        candidates.push(Candidate {
            ext_idx,
            native: native.as_str(),
            offset: *offset,
            state,
            changed,
            prev_slot,
            curr_slot,
        });
    }

    let workers = cadmpeg_core::parallelism();
    let histories = input.histories;
    let topologies: Vec<Option<Arc<AsmHistoricalTopology>>> = Schedule::at_once(workers)
        .when(topo_keys.len() >= 2)
        .map(topo_keys.len(), |idx| {
            let (history_idx, state_idx) = topo_keys[idx];
            let history = &histories[history_idx];
            history.topology(&history.states()[state_idx])
        });
    let planes: Vec<Option<FacePlanes<'_>>> = Schedule::at_once(workers)
        .when(topo_keys.len() >= 2)
        .map(topologies.len(), |idx| {
            topologies[idx].as_deref().map(FacePlanes::new)
        });

    let operands_view = operand_places.list(input.operands);
    let eval_ctx = EvalContext {
        extrusions,
        sketches_by_id: &sketches_by_id,
        groups: input.groups,
        groups_by_id: &groups_by_id,
        operands: &operands_view,
        operand_by_member: &operand_by_member,
        own_names: input.own_names.as_slice(),
        histories: input.histories,
        topologies: &topologies,
        planes: &planes,
        linear_tolerance: input.linear_tolerance,
        angular_tolerance: input.angular_tolerance,
        state_indexes: input.state_indexes,
    };

    let chunk_size = candidates.len().div_ceil(workers.max(1)).max(1);
    let chunks: Vec<&[Candidate<'_>]> = candidates.chunks(chunk_size).collect();
    let eval_results: Vec<CandidateOutcome> = Schedule::at_once(workers)
        .when(chunks.len() >= 2)
        .map(chunks.len(), |chunk_idx| {
            let mut recipe_cache = FastMap::<(usize, usize), FaceRecipeIndex>::default();
            chunks[chunk_idx]
                .iter()
                .map(|candidate| eval_candidate(&eval_ctx, candidate, &mut recipe_cache))
                .collect::<Vec<_>>()
        })
        .into_iter()
        .flatten()
        .collect();
    let mut refuse_operands = FastMap::<usize, Vec<usize>>::default();
    for (ext_idx, extrusion) in extrusions.iter().enumerate() {
        if !normals.contains_key(&extrusion.scope.id) {
            continue;
        }
        let ends = match &extrusion.travel.sides {
            TravelSides::One(end) => [Some(end), None],
            TravelSides::Two(first, second) => [Some(first), Some(second)],
            TravelSides::Symmetric(_) | TravelSides::Unread => [None, None],
        };
        let mut ops = Vec::new();
        for end in ends.into_iter().flatten() {
            if let TravelEnd::Faces { group: id, .. } = end {
                if let Some(Some(group_idx)) = groups_by_id.get(id.as_str()).copied() {
                    collect_group_read_operands(&input.groups[group_idx], &operands_view, &mut ops);
                }
            }
        }
        if !ops.is_empty() {
            refuse_operands.insert(ext_idx, ops);
        }
    }
    drop(operands_view);
    drop(operand_by_member);

    let mut targets = Targets::new();
    let mut losses = Vec::new();
    let mut mutated_operands = FastSet::<usize>::default();
    let mut settled_own_names = FastSet::<String>::default();
    let mut recipe_cache = FastMap::<(usize, usize), FaceRecipeIndex>::default();
    let mut candidate_iter = candidates.iter().zip(eval_results).peekable();

    for (ext_idx, extrusion) in extrusions.iter().enumerate() {
        let mut charged = Vec::new();
        let mut target = if candidate_iter
            .peek()
            .is_some_and(|(candidate, _)| candidate.ext_idx == ext_idx)
        {
            if let Some((_, outcome)) = candidate_iter.next() {
                let read_aliased = outcome
                    .read_operands
                    .iter()
                    .any(|idx| mutated_operands.contains(idx));
                if read_aliased {
                    reconciled(
                        extrusion,
                        sketches,
                        input,
                        &operand_places,
                        &mut recipe_cache,
                        &mut charged,
                        (&mut mutated_operands, &mut settled_own_names),
                    )?
                } else {
                    match outcome.result? {
                        None => None,
                        Some(eval) => {
                            let aliased = mutated_operands.contains(&eval.operand_idx)
                                || (eval.checked_own_name
                                    && settled_own_names
                                        .contains(&input.operands[eval.operand_idx].id));
                            if aliased {
                                reconciled(
                                    extrusion,
                                    sketches,
                                    input,
                                    &operand_places,
                                    &mut recipe_cache,
                                    &mut charged,
                                    (&mut mutated_operands, &mut settled_own_names),
                                )?
                            } else {
                                if eval.settle_own_name {
                                    let id = input.operands[eval.operand_idx].id.clone();
                                    OwnNameFace::settle(input.own_names, &id);
                                    settled_own_names.insert(id);
                                }
                                match eval.mutation {
                                    OperandMutation::None => {}
                                    OperandMutation::Clear => {
                                        let operand = &mut input.operands[eval.operand_idx];
                                        operand.resolved_face_slots.clear();
                                        operand.resolved_active_face = None;
                                        mutated_operands.insert(eval.operand_idx);
                                    }
                                    OperandMutation::SetSlot(slot) => {
                                        let operand = &mut input.operands[eval.operand_idx];
                                        operand.resolved_face_slots = vec![slot];
                                        operand.resolved_active_face = None;
                                        mutated_operands.insert(eval.operand_idx);
                                    }
                                }
                                charged = eval.losses;
                                eval.target
                            }
                        }
                    }
                }
            } else {
                None
            }
        } else {
            None
        };
        if let Some(normal) = normals.get(&extrusion.scope.id) {
            let refused = across_travel::refuse(extrusion, *normal, input);
            if !refused.losses.is_empty() {
                // Record any operand that `refuse` cleared so later aliased candidates replay live.
                if let Some(ops) = refuse_operands.get(&ext_idx) {
                    for &op_idx in ops {
                        mutated_operands.insert(op_idx);
                        settled_own_names.insert(input.operands[op_idx].id.clone());
                    }
                }
            }
            if refused.target.is_some() {
                target = refused.target;
                charged.clear();
            }
            charged.extend(refused.losses);
        }
        losses.append(&mut charged);
        if let Some(target) = target {
            targets.insert(extrusion.scope.id.clone(), target);
        }
    }
    Ok((targets, losses))
}

struct Candidate<'a> {
    ext_idx: usize,
    native: &'a str,
    offset: Option<f64>,
    state: super::face_selections::FaceSelectionState,
    changed: Vec<i64>,
    prev_slot: usize,
    curr_slot: usize,
}

struct EvalContext<'a> {
    extrusions: &'a [Extrusion<'a>],
    sketches_by_id: &'a FastMap<&'a SketchId, SketchFrame>,
    groups: &'a [DesignConstructionOperandGroup],
    groups_by_id: &'a FastMap<&'a str, Option<usize>>,
    operands: &'a Operands<'a, DesignFaceOperand>,
    operand_by_member: &'a FastMap<(Option<&'a str>, u32, u32, u32), Option<usize>>,
    own_names: &'a [OwnNameFace],
    histories: &'a [AsmHistory],
    topologies: &'a [Option<Arc<AsmHistoricalTopology>>],
    planes: &'a [Option<FacePlanes<'a>>],
    linear_tolerance: f64,
    angular_tolerance: f64,
    state_indexes: Option<&'a super::state_index::StateIndexStore>,
}

enum OperandMutation {
    None,
    Clear,
    SetSlot(i64),
}

struct CandidateOutcome {
    read_operands: Vec<usize>,
    result: Result<Option<CandidateEval>, CodecError>,
}

struct CandidateEval {
    operand_idx: usize,
    checked_own_name: bool,
    settle_own_name: bool,
    mutation: OperandMutation,
    target: Option<Target>,
    losses: Vec<LossNote>,
}

fn collect_group_read_operands(
    group: &DesignConstructionOperandGroup,
    operands: &Operands<'_, DesignFaceOperand>,
    out: &mut Vec<usize>,
) {
    for member in group.members() {
        for (pos, _) in operands.placed(group, member.value) {
            out.push(pos);
        }
    }
}

fn sole_face_operand_idx(
    group: &DesignConstructionOperandGroup,
    operand_by_member: &FastMap<(Option<&str>, u32, u32, u32), Option<usize>>,
) -> Option<usize> {
    let [member] = group.members() else {
        return None;
    };
    *operand_by_member.get(&(
        native_stream(&group.id),
        group.scope_record_index,
        group.record_index,
        member.value,
    ))?
}

fn eval_candidate(
    ctx: &EvalContext<'_>,
    candidate: &Candidate<'_>,
    recipe_cache: &mut FastMap<(usize, usize), FaceRecipeIndex>,
) -> CandidateOutcome {
    let mut read_operands = Vec::new();
    let result = eval_candidate_inner(ctx, candidate, recipe_cache, &mut read_operands);
    CandidateOutcome {
        read_operands,
        result,
    }
}

fn eval_candidate_inner(
    ctx: &EvalContext<'_>,
    candidate: &Candidate<'_>,
    recipe_cache: &mut FastMap<(usize, usize), FaceRecipeIndex>,
    read_operands: &mut Vec<usize>,
) -> Result<Option<CandidateEval>, CodecError> {
    let Extrusion {
        scope,
        travel,
        profile,
        ..
    } = &ctx.extrusions[candidate.ext_idx];
    let state = candidate.state;
    let history = &ctx.histories[state.history];
    let current = &history.states()[state.state];
    let (Some(before), Some(_)) = (
        ctx.topologies[candidate.prev_slot].as_deref(),
        ctx.topologies[candidate.curr_slot].as_deref(),
    ) else {
        return Ok(None);
    };
    let (Some(before_planes), Some(after_planes)) = (
        ctx.planes[candidate.prev_slot].as_ref(),
        ctx.planes[candidate.curr_slot].as_ref(),
    ) else {
        return Ok(None);
    };
    let Some(group_idx) = ctx.groups_by_id.get(candidate.native).copied().flatten() else {
        return Ok(None);
    };
    let group = &ctx.groups[group_idx];
    collect_group_read_operands(group, ctx.operands, read_operands);
    let start_group = match &travel.start {
        TravelStart::Faces {
            group: start_group_id,
            ..
        } => ctx
            .groups_by_id
            .get(start_group_id.as_str())
            .copied()
            .flatten()
            .map(|idx| &ctx.groups[idx]),
        _ => None,
    };
    if let Some(start_group) = start_group {
        collect_group_read_operands(start_group, ctx.operands, read_operands);
    }
    let mut selection = crate::design::face_resolve::selected_limit(scope, group, ctx.operands)?;
    let updated = current
        .transition
        .as_ref()
        .map_or(&[][..], |transition| &transition.topology.faces.updated);
    super::selection::bind_face_selection(&mut selection, scope, ctx.groups, ctx.operands, updated);
    let face = selection;
    let start_face = if let Some(start_group) = start_group {
        let mut start_sel =
            crate::design::face_resolve::selected_limit(scope, start_group, ctx.operands)?;
        super::selection::bind_face_selection(
            &mut start_sel,
            scope,
            ctx.groups,
            ctx.operands,
            updated,
        );
        selection_slots(&start_sel).and_then(|slots| sole(slots.into_iter()))
    } else {
        None
    };
    let Some(operand_idx) = sole_face_operand_idx(group, ctx.operand_by_member) else {
        return Ok(None);
    };
    let operand = &ctx.operands[operand_idx];
    let referenced: BTreeSet<_> = operand
        .recipe_references
        .iter()
        .flat_map(crate::design::face_resolve::effective_faces)
        .filter_map(|face| super::body_closures::stable_ref(face.as_str()))
        .collect();
    if referenced.is_empty() {
        return Ok(None);
    }
    let named = named_faces(operand, before);
    let targets = if named.is_empty() {
        &referenced
    } else {
        &named
    };
    let retained = selection_slots(&face).unwrap_or_default();
    let stands = !retained.is_empty() && retained.iter().all(|slot| targets.contains(slot));
    if stands && named.is_empty() {
        return Ok(None);
    }
    let kept = !retained.is_empty() && retained.iter().all(|slot| referenced.contains(slot));
    let sole_retained = match retained[..] {
        [slot] if stands => Some(slot),
        _ => None,
    };
    let recipe_key = (state.history, state.previous);
    let shared_state = ctx
        .state_indexes
        .map(|store| store.get_by_index(history, state.previous));
    let has_multi_named = named.len() > 1;
    let mut losses = Vec::new();
    if has_multi_named {
        let recipes = match &shared_state {
            Some(shared) => shared.face_recipes(before),
            None => recipe_cache
                .entry(recipe_key)
                .or_insert_with(|| FaceRecipeIndex::new(before)),
        };
        if let Some(slot) = sole_retained {
            match recipes.binds_face(operand, slot) {
                Ok(true) => return Ok(None),
                Ok(false) => {}
                Err(BudgetExhausted) => {
                    losses.push(super::deleted_named_face::work_exceeded(operand));
                }
            }
        }
    }
    let admitted = |slot: &i64| named.is_empty() || named.contains(slot);
    let derived: BTreeSet<_> = retained.into_iter().collect();
    let retained: BTreeSet<_> = derived.iter().copied().filter(admitted).collect();
    let preceding = &operand.preceding_candidate_faces;
    let candidate_face = match preceding.as_slice() {
        [face] => Some(face),
        _ => match operand.changed_candidate_faces.as_slice() {
            [face] if preceding.contains(face) => Some(face),
            _ => None,
        },
    };
    let had_candidate = !matches!(face, FaceSelection::Native(_)) || candidate_face.is_some();
    let prior: BTreeSet<_> = candidate_face
        .and_then(|face| super::body_closures::stable_ref(face.as_str()))
        .into_iter()
        .collect();
    let preceding: BTreeSet<_> = prior.iter().copied().filter(admitted).collect();
    let tolerances = (ctx.linear_tolerance, ctx.angular_tolerance);
    let sketch = profile
        .planar()
        .and_then(crate::design::profiles::PlanarProfileRef::sketch)
        .and_then(|id| ctx.sketches_by_id.get(id).copied());
    let (selected, contradicting, capped_candidate) = sketch
        .and_then(|frame| {
            let (sweep, start) =
                sweep_with_start(travel, &frame, before, start_face, ctx.angular_tolerance)?;
            let caps: Vec<_> = candidate
                .changed
                .iter()
                .filter_map(|slot| after_planes.plane(*slot))
                .collect();
            let terminal_caps: Vec<_> = caps
                .iter()
                .copied()
                .filter(|cap| {
                    start.is_some_and(|start| crosses_travel(cap, start, sweep, tolerances))
                })
                .collect();
            let retained_caps = if terminal_caps.is_empty() {
                caps.as_slice()
            } else {
                terminal_caps.as_slice()
            };
            let cap_match = |candidates, start, caps: &[&AsmHistoricalPlane]| {
                select_target(
                    candidates,
                    (before, before_planes),
                    caps,
                    start,
                    sweep,
                    candidate.offset?,
                    tolerances,
                )
            };
            let ahead = |candidates| {
                let ends = (
                    (before, before_planes),
                    caps.as_slice(),
                    candidate.offset?,
                    tolerances,
                );
                target_ahead(candidates, ends, (start?, sweep), travel)
            };
            let mut selected = ahead(targets);
            if named.len() < 2 {
                selected = selected
                    .or_else(|| cap_match(&retained, None, retained_caps))
                    .or_else(|| cap_match(&preceding, None, retained_caps));
            }
            let contradicting = match selected {
                None => ahead(&referenced),
                Some(_) => None,
            };
            let capped_candidate = contradicting
                .or_else(|| cap_match(&derived, None, retained_caps))
                .or_else(|| cap_match(&prior, None, retained_caps));
            Some((selected, contradicting, capped_candidate))
        })
        .unwrap_or_default();
    let assumed = |selection: &str| {
        let caps = contradicting.map_or_else(
            || "no stored cap confirms it alone".to_owned(),
            |other| format!("a stored cap agrees with face {other}, which does not carry the name"),
        );
        crate::loss::F3dLossCode::FeatureFaceRecipeOwnNameAssumed.note(format!(
            "Extrude termination {} selects {selection} by the names of the first prefix operand of its recipe; no complete face boundary confirms the selection, and {caps}.", operand.id
        )).about(&operand.id)
    };
    let own = if has_multi_named {
        let recipes = shared_state
            .as_ref()
            .map(|shared| shared.face_recipes(before))
            .or_else(|| recipe_cache.get(&recipe_key));
        match recipes {
            Some(recipes) => {
                let work = WorkBudget::new(MAX_FACE_RECIPE_MATCH_WORK);
                match recipes.resolve_own_name(operand, before, &work) {
                    Ok(face) => face,
                    Err(BudgetExhausted) => {
                        losses.push(super::deleted_named_face::work_exceeded(operand));
                        None
                    }
                }
            }
            None => None,
        }
    } else {
        None
    };
    if let Some(slot) = sole_retained {
        if selected == Some(slot) {
            return Ok(Some(CandidateEval {
                operand_idx,
                checked_own_name: false,
                settle_own_name: true,
                mutation: OperandMutation::None,
                target: None,
                losses,
            }));
        }
        let by_earlier_features = ctx.own_names.iter().any(|own| {
            own.operand == operand.id && own.face == slot && own.names == FaceNames::EarlierFeatures
        });
        if selected.is_none() && by_earlier_features {
            return Ok(Some(CandidateEval {
                operand_idx,
                checked_own_name: true,
                settle_own_name: false,
                mutation: OperandMutation::None,
                target: None,
                losses,
            }));
        }
        if selected.is_none() && (named.len() == 1 || own == Some(slot)) {
            let binds = if has_multi_named {
                false
            } else {
                let recipes = match &shared_state {
                    Some(shared) => shared.face_recipes(before),
                    None => recipe_cache
                        .entry(recipe_key)
                        .or_insert_with(|| FaceRecipeIndex::new(before)),
                };
                match recipes.binds_face(operand, slot) {
                    Ok(binds) => binds,
                    Err(BudgetExhausted) => {
                        losses.push(super::deleted_named_face::work_exceeded(operand));
                        false
                    }
                }
            };
            let settle_own_name = contradicting.is_some() && (has_multi_named || !binds);
            if settle_own_name {
                losses.push(assumed(&format!("preceding face {slot}")));
            }
            return Ok(Some(CandidateEval {
                operand_idx,
                checked_own_name: true,
                settle_own_name,
                mutation: OperandMutation::None,
                target: None,
                losses,
            }));
        }
        if let Some(capped) = selected.filter(|_| own == Some(slot)) {
            losses.push(crate::loss::F3dLossCode::FeatureFaceRecipeOwnNameAssumed.note(format!(
                "Extrude termination {} selects preceding face {capped} in place of face {slot}, which carries the same names of the first prefix operand of its recipe: a stored cap agrees with face {capped}.", operand.id
            )).about(&operand.id));
        }
    }
    let selected = selected.or_else(|| {
        let slot = if has_multi_named {
            let recipes = shared_state
                .as_ref()
                .map(|shared| shared.face_recipes(before))
                .or_else(|| recipe_cache.get(&recipe_key))?;
            own.or_else(|| {
                let work = WorkBudget::new(MAX_FACE_RECIPE_MATCH_WORK);
                let closest = match recipes.closest_named_faces(operand, &named, &work) {
                    Ok(closest) => closest,
                    Err(BudgetExhausted) => {
                        losses.push(super::deleted_named_face::work_exceeded(operand));
                        return None;
                    }
                };
                equal_target(&closest, &retained, before, tolerances)
            })?
        } else {
            named.first().copied()?
        };
        losses.push(assumed(&format!("preceding face {slot}")));
        Some(slot)
    });
    if selected.is_none() && stands {
        losses.push(assumed(&format!("preceding faces {retained:?}")));
        return Ok(Some(CandidateEval {
            operand_idx,
            checked_own_name: sole_retained.is_some(),
            settle_own_name: true,
            mutation: OperandMutation::None,
            target: None,
            losses,
        }));
    }
    let undecided = |selection: &str| {
        crate::loss::F3dLossCode::FeatureExtrudeTargetCandidateAssumed.note(format!(
            "Extrude termination {} selects {selection} by the candidate rules: the first prefix operand of its recipe names faces {named:?}, and no recipe node, common plane or stored cap selects one of them.", operand.id
        )).about(&operand.id)
    };
    if selected.is_none() && kept {
        losses.push(undecided(&format!("preceding faces {derived:?}")));
        return Ok(Some(CandidateEval {
            operand_idx,
            checked_own_name: sole_retained.is_some(),
            settle_own_name: true,
            mutation: OperandMutation::None,
            target: None,
            losses,
        }));
    }
    let selected = selected.or_else(|| {
        let slot = capped_candidate?;
        losses.push(undecided(&format!(
            "preceding face {slot}, with which a stored cap agrees,"
        )));
        Some(slot)
    });
    if let Some(slot) = selected {
        return Ok(Some(CandidateEval {
            operand_idx,
            checked_own_name: sole_retained.is_some(),
            settle_own_name: true,
            mutation: OperandMutation::SetSlot(slot),
            target: Some(Target {
                group: candidate.native.to_owned(),
                face: Some((state.previous_state_id, slot)),
            }),
            losses,
        }));
    }
    if had_candidate {
        losses.push(crate::loss::F3dLossCode::FeatureExtrudeTargetDisputed.note(format!(
            "Extrude termination {} retains its native recipe because its derived faces and recipe candidates have no unique stored-cap agreement.", operand.id
        )).about(&operand.id));
    }
    Ok(Some(CandidateEval {
        operand_idx,
        checked_own_name: sole_retained.is_some(),
        settle_own_name: true,
        mutation: OperandMutation::Clear,
        target: Some(Target {
            group: candidate.native.to_owned(),
            face: None,
        }),
        losses,
    }))
}

fn reconciled(
    extrusion: &Extrusion<'_>,
    sketches: &[Sketch],
    input: &mut Inputs<'_>,
    operand_places: &OperandPlaces,
    recipe_cache: &mut FastMap<(usize, usize), FaceRecipeIndex>,
    losses: &mut Vec<LossNote>,
    (mutated_operands, settled_own_names): (&mut FastSet<usize>, &mut FastSet<String>),
) -> Result<Option<Target>, CodecError> {
    let Extrusion {
        scope,
        travel,
        profile,
        ..
    } = extrusion;
    let TravelSides::One(TravelEnd::Faces {
        group: native,
        offset,
    }) = &travel.sides
    else {
        return Ok(None);
    };
    if other_component::is_elsewhere(native, input.places) {
        return Ok(None);
    }
    let Some(state) = super::face_selections::extrude_selection_state(
        scope,
        input.scope_histories.of(&scope.id),
        input.histories,
    ) else {
        return Ok(None);
    };
    let history = &input.histories[state.history];
    let current = &history.states()[state.state];
    let previous = &history.states()[state.previous];
    let Some(changed) = changed_faces(history, current, previous) else {
        return Ok(None);
    };
    let Some((before, after)) = history.topology(previous).zip(history.topology(current)) else {
        return Ok(None);
    };
    let operands = &operand_places.list(input.operands);
    let Some((group, face)) = selected_group_faces(scope, native, input.groups, operands, current)?
    else {
        return Ok(None);
    };
    let start_face = start_face_slot(travel, scope, input.groups, operands, current)?;
    let Some(operand_pos) = input
        .groups
        .iter()
        .find(|held| held.id == group.id)
        .and_then(|_| {
            let [member] = group.members() else {
                return None;
            };
            sole(
                input
                    .operands
                    .iter()
                    .enumerate()
                    .filter(|(_, operand)| {
                        in_group(operand, group) && operand.record_index() == member.value
                    })
                    .map(|(idx, _)| idx),
            )
        })
    else {
        return Ok(None);
    };
    let operand = &mut input.operands[operand_pos];
    let referenced: BTreeSet<_> = operand
        .recipe_references
        .iter()
        .flat_map(crate::design::face_resolve::effective_faces)
        .filter_map(|face| super::body_closures::stable_ref(face.as_str()))
        .collect();
    if referenced.is_empty() {
        return Ok(None);
    }
    let named = named_faces(operand, &before);
    let targets = if named.is_empty() {
        &referenced
    } else {
        &named
    };
    let retained = selection_slots(&face).unwrap_or_default();
    let stands = !retained.is_empty() && retained.iter().all(|slot| targets.contains(slot));
    if stands && named.is_empty() {
        return Ok(None);
    }
    let kept = !retained.is_empty() && retained.iter().all(|slot| referenced.contains(slot));
    let sole_retained = match retained[..] {
        [slot] if stands => Some(slot),
        _ => None,
    };
    let recipe_key = (state.history, state.previous);
    let shared_state = input
        .state_indexes
        .map(|store| store.get_by_index(history, state.previous));
    let has_multi_named = named.len() > 1;
    if has_multi_named {
        let recipes = match &shared_state {
            Some(shared) => shared.face_recipes(&before),
            None => recipe_cache
                .entry(recipe_key)
                .or_insert_with(|| FaceRecipeIndex::new(&before)),
        };
        if let Some(slot) = sole_retained {
            match recipes.binds_face(operand, slot) {
                Ok(true) => return Ok(None),
                Ok(false) => {}
                Err(BudgetExhausted) => {
                    losses.push(super::deleted_named_face::work_exceeded(operand));
                }
            }
        }
    }
    let admitted = |slot: &i64| named.is_empty() || named.contains(slot);
    let derived: BTreeSet<_> = retained.into_iter().collect();
    let retained: BTreeSet<_> = derived.iter().copied().filter(admitted).collect();
    let preceding = &operand.preceding_candidate_faces;
    let candidate = match preceding.as_slice() {
        [face] => Some(face),
        _ => match operand.changed_candidate_faces.as_slice() {
            [face] if preceding.contains(face) => Some(face),
            _ => None,
        },
    };
    let had_candidate = !matches!(face, FaceSelection::Native(_)) || candidate.is_some();
    let prior: BTreeSet<_> = candidate
        .and_then(|face| super::body_closures::stable_ref(face.as_str()))
        .into_iter()
        .collect();
    let preceding: BTreeSet<_> = prior.iter().copied().filter(admitted).collect();
    let tolerances = (input.linear_tolerance, input.angular_tolerance);
    let sketch = profile_frame(profile, sketches);
    let before_planes = FacePlanes::new(&before);
    let after_planes = FacePlanes::new(&after);
    let (selected, contradicting, capped_candidate) = sketch
        .and_then(|frame| {
            let (sweep, start) =
                sweep_with_start(travel, &frame, &before, start_face, input.angular_tolerance)?;
            let caps: Vec<_> = changed
                .iter()
                .filter_map(|slot| after_planes.plane(*slot))
                .collect();
            let terminal_caps: Vec<_> = caps
                .iter()
                .copied()
                .filter(|cap| {
                    start.is_some_and(|start| crosses_travel(cap, start, sweep, tolerances))
                })
                .collect();
            let retained_caps = if terminal_caps.is_empty() {
                caps.as_slice()
            } else {
                terminal_caps.as_slice()
            };
            let cap_match = |candidates, start, caps: &[&AsmHistoricalPlane]| {
                select_target(
                    candidates,
                    (&before, &before_planes),
                    caps,
                    start,
                    sweep,
                    (*offset)?,
                    tolerances,
                )
            };
            let ahead = |candidates| {
                let ends = (
                    (&*before, &before_planes),
                    caps.as_slice(),
                    (*offset)?,
                    tolerances,
                );
                target_ahead(candidates, ends, (start?, sweep), travel)
            };
            let mut selected = ahead(targets);
            if named.len() < 2 {
                selected = selected
                    .or_else(|| cap_match(&retained, None, retained_caps))
                    .or_else(|| cap_match(&preceding, None, retained_caps));
            }
            let contradicting = match selected {
                None => ahead(&referenced),
                Some(_) => None,
            };
            let capped_candidate = contradicting
                .or_else(|| cap_match(&derived, None, retained_caps))
                .or_else(|| cap_match(&prior, None, retained_caps));
            Some((selected, contradicting, capped_candidate))
        })
        .unwrap_or_default();
    let assumed = |selection: &str| {
        let caps = contradicting.map_or_else(
            || "no stored cap confirms it alone".to_owned(),
            |other| format!("a stored cap agrees with face {other}, which does not carry the name"),
        );
        crate::loss::F3dLossCode::FeatureFaceRecipeOwnNameAssumed.note(format!(
            "Extrude termination {} selects {selection} by the names of the first prefix operand of its recipe; no complete face boundary confirms the selection, and {caps}.", operand.id
        )).about(&operand.id)
    };
    let own = if has_multi_named {
        let recipes = shared_state
            .as_ref()
            .map(|shared| shared.face_recipes(&before))
            .or_else(|| recipe_cache.get(&recipe_key));
        match recipes {
            Some(recipes) => {
                let work = WorkBudget::new(MAX_FACE_RECIPE_MATCH_WORK);
                match recipes.resolve_own_name(operand, &before, &work) {
                    Ok(face) => face,
                    Err(BudgetExhausted) => {
                        losses.push(super::deleted_named_face::work_exceeded(operand));
                        None
                    }
                }
            }
            None => None,
        }
    } else {
        None
    };
    if let Some(slot) = sole_retained {
        if selected == Some(slot) {
            OwnNameFace::settle(input.own_names, &operand.id);
            settled_own_names.insert(operand.id.clone());
            return Ok(None);
        }
        let by_earlier_features = input.own_names.iter().any(|own| {
            own.operand == operand.id && own.face == slot && own.names == FaceNames::EarlierFeatures
        });
        if selected.is_none() && by_earlier_features {
            return Ok(None);
        }
        if selected.is_none() && (named.len() == 1 || own == Some(slot)) {
            let binds = if has_multi_named {
                false
            } else {
                let recipes = match &shared_state {
                    Some(shared) => shared.face_recipes(&before),
                    None => recipe_cache
                        .entry(recipe_key)
                        .or_insert_with(|| FaceRecipeIndex::new(&before)),
                };
                match recipes.binds_face(operand, slot) {
                    Ok(binds) => binds,
                    Err(BudgetExhausted) => {
                        losses.push(super::deleted_named_face::work_exceeded(operand));
                        false
                    }
                }
            };
            if contradicting.is_some() && (has_multi_named || !binds) {
                OwnNameFace::settle(input.own_names, &operand.id);
                settled_own_names.insert(operand.id.clone());
                losses.push(assumed(&format!("preceding face {slot}")));
            }
            return Ok(None);
        }
        if let Some(capped) = selected.filter(|_| own == Some(slot)) {
            losses.push(crate::loss::F3dLossCode::FeatureFaceRecipeOwnNameAssumed.note(format!(
                "Extrude termination {} selects preceding face {capped} in place of face {slot}, which carries the same names of the first prefix operand of its recipe: a stored cap agrees with face {capped}.", operand.id
            )).about(&operand.id));
        }
    }
    OwnNameFace::settle(input.own_names, &operand.id);
    settled_own_names.insert(operand.id.clone());
    let selected = selected.or_else(|| {
        let slot = if has_multi_named {
            let recipes = shared_state
                .as_ref()
                .map(|shared| shared.face_recipes(&before))
                .or_else(|| recipe_cache.get(&recipe_key))?;
            own.or_else(|| {
                let work = WorkBudget::new(MAX_FACE_RECIPE_MATCH_WORK);
                let closest = match recipes.closest_named_faces(operand, &named, &work) {
                    Ok(closest) => closest,
                    Err(BudgetExhausted) => {
                        losses.push(super::deleted_named_face::work_exceeded(operand));
                        return None;
                    }
                };
                equal_target(&closest, &retained, &before, tolerances)
            })?
        } else {
            named.first().copied()?
        };
        losses.push(assumed(&format!("preceding face {slot}")));
        Some(slot)
    });
    if selected.is_none() && stands {
        losses.push(assumed(&format!("preceding faces {retained:?}")));
        return Ok(None);
    }
    let undecided = |selection: &str| {
        crate::loss::F3dLossCode::FeatureExtrudeTargetCandidateAssumed.note(format!(
            "Extrude termination {} selects {selection} by the candidate rules: the first prefix operand of its recipe names faces {named:?}, and no recipe node, common plane or stored cap selects one of them.", operand.id
        )).about(&operand.id)
    };
    if selected.is_none() && kept {
        losses.push(undecided(&format!("preceding faces {derived:?}")));
        return Ok(None);
    }
    let selected = selected.or_else(|| {
        let slot = capped_candidate?;
        losses.push(undecided(&format!(
            "preceding face {slot}, with which a stored cap agrees,"
        )));
        Some(slot)
    });
    if let Some(slot) = selected {
        operand.resolved_face_slots = vec![slot];
        operand.resolved_active_face = None;
        mutated_operands.insert(operand_pos);
        return Ok(Some(Target {
            group: native.clone(),
            face: Some((state.previous_state_id, slot)),
        }));
    }
    operand.resolved_face_slots.clear();
    operand.resolved_active_face = None;
    mutated_operands.insert(operand_pos);
    if had_candidate {
        losses.push(crate::loss::F3dLossCode::FeatureExtrudeTargetDisputed.note(format!(
            "Extrude termination {} retains its native recipe because its derived faces and recipe candidates have no unique stored-cap agreement.", operand.id
        )).about(&operand.id));
    }
    Ok(Some(Target {
        group: native.clone(),
        face: None,
    }))
}

fn equal_target(
    closest: &[i64],
    retained: &BTreeSet<i64>,
    before: &AsmHistoricalTopology,
    tolerances: (f64, f64),
) -> Option<i64> {
    let (&first, others) = closest.split_first()?;
    if others.is_empty() {
        return Some(first);
    }
    if let Some(slot) = sole(retained.iter()).filter(|slot| closest.contains(slot)) {
        return Some(*slot);
    }
    share_plane(closest, before, tolerances).then_some(first)
}

pub(super) fn sole_face_member_by_id<'a>(
    group_id: &str,
    groups: &[DesignConstructionOperandGroup],
    operands: &'a mut [DesignFaceOperand],
) -> Option<&'a mut DesignFaceOperand> {
    let group = sole(groups.iter().filter(|held| held.id == group_id))?;
    sole_face_operand(group, operands)
}

pub(super) fn in_group(
    operand: &DesignFaceOperand,
    group: &DesignConstructionOperandGroup,
) -> bool {
    operand.scope_record_index == group.scope_record_index
        && operand.group_record_index() == Some(group.record_index)
        && cadmpeg_f3d_native::ids::native_stream(&operand.id)
            == cadmpeg_f3d_native::ids::native_stream(&group.id)
}

pub(super) fn sole_face_operand<'a>(
    group: &DesignConstructionOperandGroup,
    operands: &'a mut [DesignFaceOperand],
) -> Option<&'a mut DesignFaceOperand> {
    let [member] = group.members() else {
        return None;
    };
    sole(
        operands
            .iter_mut()
            .filter(|operand| in_group(operand, group) && operand.record_index() == member.value),
    )
}

pub(super) fn aligned(left: Vector3, right: Vector3, angular: f64) -> bool {
    let (Some(left), Some(right)) = (
        UnitVector3::normalized(left),
        UnitVector3::normalized(right),
    ) else {
        return false;
    };
    parallel::directions(left, right, angular.sin()).is_some()
}

pub(super) fn share_plane(
    faces: &[i64],
    topology: &AsmHistoricalTopology,
    (linear, angular): (f64, f64),
) -> bool {
    let sine = angular.sin();
    let mut planes = faces
        .iter()
        .map(|slot| exact_plane(topology, *slot).and_then(AsmHistoricalPlane::point_normal));
    let Some(Some(plane)) = planes.next() else {
        return false;
    };
    planes.all(|other| {
        other
            .and_then(|other| parallel::planes(plane, other, sine))
            .is_some_and(|(_, offset)| offset.abs() <= linear)
    })
}

pub(super) fn profile_frame(profile: &ProfileRef, sketches: &[Sketch]) -> Option<SketchFrame> {
    let id = profile.planar()?.sketch()?;
    let sketch = sketches.iter().find(|sketch| sketch.id == *id)?;
    Some(sketch.frame)
}

fn crosses_travel(
    cap: &AsmHistoricalPlane,
    start: Point3,
    sweep: Vector3,
    (linear, angular): (f64, f64),
) -> bool {
    aligned(cap.normal, sweep, angular) && cap.origin.vector_from(start).dot(sweep).abs() > linear
}

pub(super) fn sweep_with_start(
    travel: &crate::design::extrude_travel::ExtrudeTravel,
    frame: &SketchFrame,
    before: &AsmHistoricalTopology,
    start_face: Option<i64>,
    angular_tolerance: f64,
) -> Option<(Vector3, Option<Point3>)> {
    let (sweep, start) = travel.sweep(frame)?;
    let start = start.or_else(|| {
        let TravelStart::Faces { offset, .. } = &travel.start else {
            return None;
        };
        let slot = start_face?;
        let offset = along_face(before, slot, *offset, sweep, angular_tolerance);
        Some(exact_plane(before, slot)?.origin.translated(sweep, offset))
    });
    Some((sweep, start))
}

pub(super) fn apply_extrude_state<T>(
    scopes: &mut [cadmpeg_f3d_native::records::feature::scope::DesignParameterScope],
    items: impl IntoIterator<Item = (String, T)>,
    mut apply: impl FnMut(&mut cadmpeg_f3d_native::records::feature::scope::DesignExtrudeScope, T),
) {
    for (id, value) in items {
        let Some(scope) = scopes.iter_mut().find(|scope| scope.id == id) else {
            continue;
        };
        if let cadmpeg_f3d_native::records::feature::scope::DesignScopePayloadMut::Extrude(Some(
            extrude,
        )) = scope.payload_mut()
        {
            apply(extrude, value);
        }
    }
}

pub(super) fn changed_faces(
    history: &AsmHistory,
    current: &AsmDeltaState,
    previous: &AsmDeltaState,
) -> Option<Vec<i64>> {
    super::face_boundaries::fold_family_deltas(
        history,
        current,
        previous.state_id,
        true,
        |delta| &delta.faces,
        |(changed, seen): &mut (Vec<i64>, HashSet<i64>), faces| {
            for slot in faces.inserted.iter().chain(&faces.updated) {
                if seen.insert(*slot) {
                    changed.push(*slot);
                }
            }
        },
    )
    .map(|(changed, _)| changed)
}

fn selected_group_faces<'a>(
    scope: &cadmpeg_f3d_native::records::feature::scope::DesignParameterScope,
    group_id: &str,
    groups: &'a [DesignConstructionOperandGroup],
    operands: &Operands<'_, DesignFaceOperand>,
    current: &AsmDeltaState,
) -> Result<Option<(&'a DesignConstructionOperandGroup, FaceSelection)>, CodecError> {
    let Some(group) = sole(groups.iter().filter(|held| held.id == group_id)) else {
        return Ok(None);
    };
    let mut selection = crate::design::face_resolve::selected_limit(scope, group, operands)?;
    let updated = current
        .transition
        .as_ref()
        .map_or(&[][..], |transition| &transition.topology.faces.updated);
    super::selection::bind_face_selection(&mut selection, scope, groups, operands, updated);
    Ok(Some((group, selection)))
}

pub(super) fn start_face_slot(
    travel: &crate::design::extrude_travel::ExtrudeTravel,
    scope: &cadmpeg_f3d_native::records::feature::scope::DesignParameterScope,
    groups: &[DesignConstructionOperandGroup],
    operands: &Operands<'_, DesignFaceOperand>,
    current: &AsmDeltaState,
) -> Result<Option<i64>, CodecError> {
    let TravelStart::Faces { group, .. } = &travel.start else {
        return Ok(None);
    };
    Ok(
        selected_group_faces(scope, group, groups, operands, current)?
            .and_then(|(_, face)| selection_slots(&face))
            .and_then(|slots| sole(slots.into_iter())),
    )
}

fn selection_slots(face: &FaceSelection) -> Option<Vec<i64>> {
    match face {
        FaceSelection::Resolved { faces, .. } => faces
            .iter()
            .map(|face| super::body_closures::stable_ref(face.as_str()))
            .collect(),
        FaceSelection::Historical { faces, .. } => faces
            .iter()
            .map(|face| face.as_str().rsplit_once(':')?.1.parse().ok())
            .collect(),
        _ => None,
    }
}

pub(super) fn exact_plane(
    topology: &AsmHistoricalTopology,
    slot: i64,
) -> Option<&AsmHistoricalPlane> {
    super::topology_rows::plane_of_face(topology, slot)
}

/// The only target that `along` finds ahead of the travel. A one-sided travel
/// to a face also goes against `sweep`, because the target plane gives its
/// direction.
pub(super) fn sole_target_ahead<T>(
    sweep: Vector3,
    travel: &crate::design::extrude_travel::ExtrudeTravel,
    along: impl Fn(Vector3) -> Vec<T>,
) -> Option<T> {
    let mut ahead = along(sweep);
    if ahead.is_empty() && matches!(travel.sides, TravelSides::One(_)) {
        ahead = along(sweep.scale(-1.0));
    }
    sole(ahead.into_iter())
}

/// The target that lies ahead of the start along the travel.
fn target_ahead(
    referenced: &BTreeSet<i64>,
    (before, caps, offset, tolerances): (
        (&AsmHistoricalTopology, &FacePlanes<'_>),
        &[&AsmHistoricalPlane],
        f64,
        (f64, f64),
    ),
    (start, sweep): (Point3, Vector3),
    travel: &crate::design::extrude_travel::ExtrudeTravel,
) -> Option<i64> {
    sole_target_ahead(sweep, travel, |sweep| {
        passing_targets(
            referenced,
            before,
            caps,
            Some(start),
            sweep,
            offset,
            tolerances,
        )
    })
}

fn select_target(
    referenced: &BTreeSet<i64>,
    before: (&AsmHistoricalTopology, &FacePlanes<'_>),
    caps: &[&AsmHistoricalPlane],
    start: Option<Point3>,
    sweep: Vector3,
    offset: f64,
    tolerances: (f64, f64),
) -> Option<i64> {
    sole(passing_targets(referenced, before, caps, start, sweep, offset, tolerances).into_iter())
}

/// The referenced faces whose plane, moved by `offset`, holds a cap and lies
/// ahead of `start` along `sweep`.
fn passing_targets(
    referenced: &BTreeSet<i64>,
    (before, before_planes): (&AsmHistoricalTopology, &FacePlanes<'_>),
    caps: &[&AsmHistoricalPlane],
    start: Option<Point3>,
    sweep: Vector3,
    offset: f64,
    tolerances: (f64, f64),
) -> Vec<i64> {
    let (linear, angular) = tolerances;
    let length = sweep.norm();
    if !length.is_finite() || length <= 0.0 {
        return Vec::new();
    }
    let sweep = sweep.scale(length.recip());
    let matching = referenced.iter().copied().filter(|slot| {
        let Some(target) = before_planes.plane(*slot) else {
            return false;
        };
        if !aligned(target.normal, sweep, angular) {
            return false;
        }
        let offset = along_face(before, *slot, offset, sweep, angular);
        let end = target.origin.translated(sweep, offset);
        start.is_none_or(|start| end.vector_from(start).dot(sweep) > linear)
            && caps.iter().any(|cap| {
                aligned(cap.normal, sweep, angular)
                    && cap.origin.vector_from(end).dot(sweep).abs() <= linear
            })
    });
    matching.collect()
}

pub(crate) mod opposed_normal;
pub(crate) mod other_component;
pub(crate) mod shown_end;
#[cfg(test)]
mod tests;
