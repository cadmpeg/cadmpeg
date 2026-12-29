// SPDX-License-Identifier: Apache-2.0
//! Checks of resolved states (§5.4, §5.5). Every check of a state's names,
//! owners, members, instance bodies, poses, and closure runs against the
//! resolved state.

use std::collections::{BTreeSet, HashMap};

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;

use super::selections::check_path;
use cadmpeg_ir::design::evaluation::{Evaluation, EvaluationStatus};
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::ids::ConfigurationId;
use cadmpeg_ir::identity_hash::FastBuildHasher;
use cadmpeg_ir::ids::BodyId;
use cadmpeg_ir::index::ModelIndex;
use cadmpeg_ir::process::state::ProcessState;
use cadmpeg_ir::queries::design::{DesignRecords, MemberKey, OfKey, PositionKey};
use cadmpeg_ir::queries::states::state::{Applied, RefGraph, State};
use cadmpeg_ir::queries::states::walk::{Bottom, Forest, Stored};
use cadmpeg_ir::queries::states::{arenas, delta_records, Arena, Resolver};
use cadmpeg_ir::report::check::{Check, Finding};
use state_topology::StateRules;

pub(super) fn check_resolved_states(
    ctx: &DecodeContext<'_>,
    index: &DesignRecords<'_>,
    ids: &ModelIndex<'_>,
    workers: usize,
    findings: &mut Vec<Finding>,
) -> Result<(), CodecError> {
    let ir = index.ir;
    let has_names = !ir.design.names.entries().is_empty();
    let has_evaluations = ir
        .design
        .evaluations
        .iter()
        .any(|evaluation| evaluation.content.is_some());
    if !has_names && !has_evaluations {
        return Ok(());
    }
    if has_names {
        check_current_names(ir, &arenas(&ir.geometry), findings);
    }
    let unproduced: BTreeSet<&BodyId> = ir
        .design
        .scopes
        .iter()
        .flat_map(|scope| &scope.unproduced)
        .collect();
    if !has_evaluations && unproduced.is_empty() {
        return Ok(());
    }
    let evaluations = &ir.design.evaluations;
    let deltas = || {
        evaluations
            .iter()
            .filter_map(|evaluation| evaluation.content.as_ref().map(|content| &content.delta))
    };
    let graph = RefGraph::new(
        ctx,
        std::iter::once(&ir.geometry).chain(delta_records(deltas())),
        Some(ids),
    )?;
    let resolver = Resolver::new(index, &graph);
    if has_names && !unproduced.is_empty() {
        let extent = resolver.geometry_extent(unproduced.iter().copied(), true);
        for (entity, entry) in &extent.names {
            if entry.name.is_some() {
                super::error(
                    findings,
                    entity.id(),
                    cadmpeg_ir::rule!(
                        "design.entity-unproduced-body-must-no-structured",
                        "an entity of an unproduced body must have no structured name"
                    ),
                );
            }
        }
    }
    if !has_evaluations {
        return Ok(());
    }
    let large_graph = graph.record_count() >= 150_000;
    let resolved_workers = if large_graph {
        workers.min(12)
    } else {
        workers
    };
    let forest = Forest::of_evaluations(evaluations);
    let (bottoms, children) = forest.branches();
    let bottoms: Vec<(Bottom<'_>, Vec<usize>)> = bottoms.into_iter().collect();
    let mut by_record = vec![Vec::new(); evaluations.len()];
    let mut ruled = vec![Vec::new(); evaluations.len()];
    let mut committed_bottoms = 0;
    if bottoms.len() >= 2 && resolved_workers > 1 {
        let weights: Vec<usize> = bottoms
            .iter()
            .map(|(_, roots)| below_roots(evaluations, &children, roots))
            .collect();
        let total = weights.iter().sum::<usize>().max(1);
        #[cfg(test)]
        let cap =
            cadmpeg_ir::test_support::evaluation_work::EVALUATION_CAP.with(std::cell::Cell::get);
        let wave_size = resolved_workers.checked_mul(4).unwrap_or(resolved_workers);
        for wave_start in (0..bottoms.len()).step_by(wave_size) {
            let wave_end = (wave_start + wave_size).min(bottoms.len());
            let wave: Vec<usize> = (wave_start..wave_end).collect();
            if wave.len() < 2 {
                break;
            }
            let checked = ctx.fork_prefix(resolved_workers, &wave, |fork_ctx, &idx| {
                let weight = weights[idx];
                let run = || {
                    let (below, roots) = &bottoms[idx];
                    let Some(initial_state) = resolver.bottom(true, *below) else {
                        return Some(Vec::new());
                    };
                    let rules = StateRules::new(fork_ctx, ids.native_view());
                    let inner_workers = if bottoms.len() >= resolved_workers
                        || (large_graph && bottoms.len() >= 4)
                    {
                        1
                    } else {
                        (resolved_workers * weight)
                            .div_ceil(total)
                            .clamp(1, resolved_workers)
                    };
                    let mut ruled = vec![Vec::new(); evaluations.len()];
                    let mut state = Some(initial_state);
                    let walked = rules
                        .run(inner_workers, &mut ruled, |checks| {
                            let state = match state.take() {
                                Some(state) => state,
                                None => match resolver.bottom(true, *below) {
                                    Some(state) => state,
                                    None => return Ok(Vec::new()),
                                },
                            };
                            WalkBottom {
                                index,
                                forest: &forest,
                                children: &children,
                                unproduced: &unproduced,
                            }
                            .walk(state, roots, true, checks)
                        })
                        .ok()?;
                    let mut results = Vec::new();
                    for (at, mut found, stored) in walked {
                        found.append(&mut ruled[at]);
                        found.extend(stored);
                        if !found.is_empty() {
                            results.push((at, found));
                        }
                    }
                    Some(results)
                };
                #[cfg(test)]
                if let Some(cap) = cap {
                    return cadmpeg_ir::test_support::evaluation_work::with_evaluation_cap(
                        cap, run,
                    );
                }
                run()
            });
            let wave_refused = checked.len() < wave.len();
            committed_bottoms += checked.len();
            for (at, found) in checked.into_iter().flatten() {
                by_record[at] = found;
            }
            if wave_refused {
                break;
            }
        }
    }
    let rule_workers = if bottoms.len() == 1 {
        resolved_workers
    } else {
        1
    };
    for (below, roots) in &bottoms[committed_bottoms..] {
        let Some(state) = resolver.bottom(true, *below) else {
            continue;
        };
        let mut committed = 0;
        if bottoms.len() == 1 && resolved_workers > 1 && roots.len() > 1 {
            let changed = roots
                .iter()
                .filter_map(|&at| evaluations[at].content.as_ref())
                .map(|content| {
                    content.delta.records.vertices.len() + content.delta.records.edges.len()
                })
                .sum::<usize>();
            let copies = match below {
                Bottom::Empty => resolved_workers,
                Bottom::Current(..) => changed / state.len().max(evaluations.len()),
            };
            let width = copies.min(resolved_workers).min(roots.len()).max(1);
            let batches: Vec<_> = roots.chunks(roots.len().div_ceil(width)).collect();
            let weighted = batches
                .iter()
                .map(|&batch| (batch, below_roots(evaluations, &children, batch)))
                .collect::<Vec<_>>();
            let total = weighted
                .iter()
                .map(|&(_, weight)| weight)
                .sum::<usize>()
                .max(1);
            #[cfg(test)]
            let cap = cadmpeg_ir::test_support::evaluation_work::EVALUATION_CAP
                .with(std::cell::Cell::get);
            let checked = ctx.fork_prefix(width, &weighted, |fork_ctx, &(batch, weight)| {
                let run = || {
                    let rules = StateRules::new(fork_ctx, ids.native_view());
                    let per_batch_cap = (resolved_workers / width).max(1);
                    let rule_workers = (resolved_workers * weight)
                        .div_ceil(total)
                        .clamp(1, per_batch_cap);
                    let mut ruled = vec![Vec::new(); evaluations.len()];
                    let walked = rules
                        .run(rule_workers, &mut ruled, |checks| {
                            WalkBottom {
                                index,
                                forest: &forest,
                                children: &children,
                                unproduced: &unproduced,
                            }
                            .walk(
                                state.clone(),
                                batch,
                                batch.last() == roots.last(),
                                checks,
                            )
                        })
                        .ok()?;
                    let mut results = Vec::new();
                    for (at, mut found, stored) in walked {
                        found.append(&mut ruled[at]);
                        found.extend(stored);
                        if !found.is_empty() {
                            results.push((at, found));
                        }
                    }
                    Some(results)
                };
                #[cfg(test)]
                if let Some(cap) = cap {
                    return cadmpeg_ir::test_support::evaluation_work::with_evaluation_cap(
                        cap, run,
                    );
                }
                run()
            });
            for (results, batch) in checked.into_iter().zip(&batches) {
                for (at, found) in results {
                    by_record[at] = found;
                }
                committed += batch.len();
            }
            if committed == roots.len() {
                continue;
            }
        }
        let rules = StateRules::new(ctx, ids.native_view());
        let mut state = Some(state);
        let results = rules.run(rule_workers, &mut ruled, |checks| {
            let state = match state.take() {
                Some(state) => state,
                None => {
                    let Some(state) = resolver.bottom(true, *below) else {
                        return Ok(Vec::new());
                    };
                    state
                }
            };
            WalkBottom {
                index,
                forest: &forest,
                children: &children,
                unproduced: &unproduced,
            }
            .walk(state, &roots[committed..], true, checks)
        })?;
        for (at, mut found, stored) in results {
            found.append(&mut ruled[at]);
            found.extend(stored);
            by_record[at] = found;
        }
    }
    findings.extend(by_record.into_iter().flatten());
    Ok(())
}

struct WalkBottom<'ir, 'g, 'b> {
    index: &'b DesignRecords<'ir>,
    forest: &'b Forest<'g>,
    children: &'b [Vec<usize>],
    unproduced: &'b BTreeSet<&'ir BodyId>,
}

type BottomWalkItem = (usize, Vec<Finding>, Vec<Finding>);

impl<'g> WalkBottom<'_, 'g, '_> {
    fn walk(
        &self,
        state: State<'g>,
        roots: &[usize],
        last_group: bool,
        checks: &mut state_topology::Checks<'_, '_, '_, 'g>,
    ) -> Result<Vec<BottomWalkItem>, CodecError> {
        let mut results = Vec::new();
        self.forest.walk_roots(
            state,
            roots,
            self.children,
            last_group,
            |at, record, state| {
                let (Stored::Evaluation(evaluation), Some(delta)) = (record, record.delta()) else {
                    return Ok(());
                };
                let mut found = Vec::new();
                let applied = apply_evaluation(
                    self.index,
                    state,
                    evaluation,
                    delta,
                    self.unproduced,
                    &mut found,
                )?;
                checks.check(
                    at,
                    state,
                    &applied,
                    evaluation.id.as_str(),
                    evaluation.status == EvaluationStatus::Current,
                )?;
                let mut stored = Vec::new();
                check_stored_bodies(self.index, evaluation, state, &mut stored);
                results.push((at, found, stored));
                Ok(())
            },
        )?;
        Ok(results)
    }
}

fn below_roots(evaluations: &[Evaluation], children: &[Vec<usize>], roots: &[usize]) -> usize {
    let mut stack = roots.to_vec();
    let mut weight = 0;
    while let Some(at) = stack.pop() {
        weight += 1 + evaluations[at].content.as_ref().map_or(0, |content| {
            content.delta.records.vertices.len() + content.delta.records.edges.len()
        });
        stack.extend(&children[at]);
    }
    weight
}

fn apply_evaluation<'a>(
    index: &DesignRecords<'_>,
    state: &mut State<'a>,
    evaluation: &'a Evaluation,
    delta: &'a cadmpeg_ir::design::evaluation::StateDelta,
    unproduced: &BTreeSet<&BodyId>,
    findings: &mut Vec<Finding>,
) -> Result<Applied, CodecError> {
    let id = evaluation.id.as_str();

    let applied = state.apply(
        true,
        delta,
        Some(&mut |shared: &str, previous, arena| {
            shared_id(findings, id, shared, previous, arena);
        }),
    )?;
    for body in unproduced {
        if state.holds(Arena::Body, body.as_str()) {
            super::error(
                findings,
                id,
                cadmpeg_ir::rule!(
                    "design.evaluation-states-unproduced-body",
                    "evaluation states unproduced body {}",
                    body.as_str()
                ),
            );
        }
    }
    let root = Some(evaluation.scope.as_str());
    check_entries(index, state, root, index.moved_occurrences(), id, findings);
    check_closure(state, id, findings);
    Ok(applied)
}

fn shared_id(findings: &mut Vec<Finding>, holder: &str, id: &str, previous: Arena, arena: Arena) {
    super::error(
        findings,
        holder,
        cadmpeg_ir::rule!(
            "design.two-records-resolved-state-share-id",
            "two records of the resolved state share id {id}: a {} record and a {arena} record",
            previous
        ),
    );
}

fn check_current_names(
    ir: &cadmpeg_ir::document::CadIr,
    geometry: &HashMap<&str, Arena, FastBuildHasher>,
    findings: &mut Vec<Finding>,
) {
    for entity in ir.design.names.entries().keys() {
        let (arena, id) = Arena::of_entity(entity);
        let held = geometry.get(id) == Some(&arena);
        if !held {
            super::error(
                findings,
                id,
                cadmpeg_ir::rule!(
                    "design.name-entry-names-no-record-current",
                    "name entry names {id}, which is no record of the current geometry's {arena}"
                ),
            );
        }
    }
}

fn check_entries(
    index: &DesignRecords<'_>,
    state: &State<'_>,
    root: Option<&str>,
    moved: &BTreeSet<&str>,
    evaluation: &str,
    findings: &mut Vec<Finding>,
) {
    for entity in &state.unheld {
        let (arena, id) = Arena::of_entity(entity);
        super::error(
            findings,
            evaluation,
            cadmpeg_ir::rule!(
                "design.name-entry-names-no-record-resolved",
                "name entry names {id}, which is no record of the resolved state's {arena}"
            ),
        );
    }
    for (body, owner) in &state.owners {
        if !state.holds(Arena::Body, body.as_str()) {
            super::error(
                findings,
                evaluation,
                cadmpeg_ir::rule!(
                    "design.owner-entry-names-no-body-resolved",
                    "owner entry names {}, which is no body of the resolved state",
                    body.as_str()
                ),
            );
        }
        if !index.definitions.contains_key(owner.as_str()) {
            super::error(
                findings,
                evaluation,
                cadmpeg_ir::rule!(
                    "design.owner-entry-names-no-product-definition",
                    "owner entry names {}, which is no product definition",
                    owner.as_str()
                ),
            );
        }
    }
    for (occurrence, owner) in &state.members {
        if !index.occurrences.contains_key(occurrence) {
            super::error(
                findings,
                evaluation,
                cadmpeg_ir::rule!(
                    "design.member-entry-names-no-occurrence-model",
                    "member entry names {occurrence}, which is no occurrence of the model"
                ),
            );
        }
        if !index.definitions.contains_key(owner.as_str()) {
            super::error(
                findings,
                evaluation,
                cadmpeg_ir::rule!(
                    "design.member-entry-names-no-product-definition",
                    "member entry names {}, which is no product definition",
                    owner.as_str()
                ),
            );
        }
    }
    for (path, bodies) in &state.instance_bodies {
        check_path(index, root, path, moved, evaluation, findings);
        for body in *bodies {
            if !state.holds(Arena::Body, body.as_str()) {
                super::error(
                    findings,
                    evaluation,
                    cadmpeg_ir::rule!(
                        "design.instance-body-entry-lists-no-body",
                        "instance-body entry lists {}, which is no body of the resolved state",
                        body.as_str()
                    ),
                );
            }
        }
    }
    for path in state.poses.keys() {
        check_path(index, root, path, moved, evaluation, findings);
    }
}

fn check_closure(state: &State<'_>, evaluation: &str, findings: &mut Vec<Finding>) {
    for (id, target) in &state.open {
        super::error(
            findings,
            evaluation,
            cadmpeg_ir::rule!("design.record-resolved-state-references-state-does", "record {id} of the resolved state references {target}, which the state does not hold"),
        );
    }
}

/// Where the state after a stored-geometry feature is stored, it holds each
/// body that the feature's definition in the evaluation's configuration
/// names (§5.10).
fn check_stored_bodies(
    index: &DesignRecords<'_>,
    evaluation: &Evaluation,
    state: &State<'_>,
    findings: &mut Vec<Finding>,
) {
    let OfKey::State(PositionKey::After(MemberKey::Feature(feature))) = OfKey::of(&evaluation.of)
    else {
        return;
    };
    let Some(feature) = index.features.get(feature) else {
        return;
    };
    let configuration = evaluation
        .configuration
        .as_ref()
        .map(ConfigurationId::as_str);
    let Some(FeatureOperation::Stored {
        bodies: Some(bodies),
        ..
    }) = index
        .definition_in(feature, configuration, None)
        .map(|definition| &definition.operation)
    else {
        return;
    };
    for body in bodies {
        if !state.holds(Arena::Body, body.as_str()) {
            super::error(
                findings,
                evaluation.id.as_str(),
                cadmpeg_ir::rule!(
                    "design.stored-feature-names-no-body-state",
                    "stored feature {} names {}, which is no body of the state after it",
                    feature.id.as_str(),
                    body.as_str()
                ),
            );
        }
    }
}

/// Each process state with content resolves like an evaluation (§7.9): its
/// chain of process states, down to a design base, with each delta applied.
/// `scope` gives the design scope of a state's setup, which a `Current` base
/// reads. Every resolved state's entries name what it holds, and it is
/// closed. Findings are reported under [`Check::Process`].
pub(in crate::validate) fn check_process_states<'a>(
    ctx: &DecodeContext<'_>,
    index: &DesignRecords<'a>,
    ids: &ModelIndex<'_>,
    scope: impl Fn(&ProcessState) -> Option<&'a str>,
    workers: usize,
    findings: &mut Vec<Finding>,
) -> Result<(), CodecError> {
    let ir = index.ir;
    let states = &ir.process.states;
    if states.iter().all(|state| state.content.is_none()) {
        return Ok(());
    }
    let deltas = ir
        .design
        .evaluations
        .iter()
        .filter_map(|evaluation| evaluation.content.as_ref().map(|content| &content.delta))
        .chain(
            states
                .iter()
                .filter_map(|state| state.content.as_ref().map(|content| &content.delta)),
        );
    let graph = RefGraph::new(
        ctx,
        std::iter::once(&ir.geometry).chain(delta_records(deltas)),
        Some(ids),
    )?;
    let resolver = Resolver::new(index, &graph);
    let moved = index.moved_occurrences();
    let rules = StateRules::new(ctx, ids.native_view());
    let forest = Forest::of_process_states(&ir.design.evaluations, states, &scope);
    let offset = ir.design.evaluations.len();
    let mut ruled: Vec<Vec<Finding>> = vec![Vec::new(); states.len()];
    let found = rules.run(workers, &mut ruled, |checks| {
        let mut found: Vec<Vec<Finding>> = vec![Vec::new(); states.len()];
        forest.walk(
            |bottom| Ok(resolver.bottom(true, bottom)),
            |at, record, state| {
                let Some(delta) = record.delta() else {
                    return Ok(());
                };
                let Stored::Process(process) = record else {
                    state.apply(true, delta, None)?;
                    return Ok(());
                };
                let id = process.id.as_str();
                let findings = &mut found[at - offset];
                let applied = state.apply(
                    true,
                    delta,
                    Some(&mut |shared: &str, previous, arena| {
                        shared_id(findings, id, shared, previous, arena);
                    }),
                )?;
                check_entries(index, state, scope(process), moved, id, findings);
                check_closure(state, id, findings);
                let caches = process.status == EvaluationStatus::Current;
                checks.check(at - offset, state, &applied, id, caches)?;
                Ok(())
            },
        )?;
        Ok(found)
    })?;
    findings.extend(
        found
            .into_iter()
            .zip(ruled)
            .flat_map(|(found, ruled)| found.into_iter().chain(ruled))
            .map(|finding| Finding {
                check: Check::Process,
                ..finding
            }),
    );
    Ok(())
}

mod state_topology;
#[cfg(test)]
mod tests;

#[cfg(test)]
mod multi_scope_tests {
    use super::check_resolved_states;
    use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};
    use cadmpeg_ir::design::container::{Container, OrderedKind, Rollback};
    use cadmpeg_ir::design::evaluation::{EvaluationStatus, StateBase, StateContent, StateDelta};
    use cadmpeg_ir::design::ids::ConfigurationId;
    use cadmpeg_ir::design::refs::{Evaluated, Member, Position};
    use cadmpeg_ir::design::scope::DesignScope;
    use cadmpeg_ir::ids::{BodyId, ProductDefinitionId};
    use cadmpeg_ir::index::ModelIndex;
    use cadmpeg_ir::products::{ProductDefinition, ProductDefinitionKind, Storage};
    use cadmpeg_ir::queries::design::DesignRecords;
    use cadmpeg_ir::report::check::Finding;
    use cadmpeg_ir::test_support::design::{
        body, configuration, document, evaluation, feature, id, stored, unresolved,
    };

    #[test]
    fn resolved_states_parallel_bottoms_matches_serial_on_multi_scope_refusals() {
        let base = document();
        let body_id: BodyId = body(&base);
        let mut ir = base;
        for scope_idx in 1..9_usize {
            let scope_id: ProductDefinitionId = id("definition", &format!("part-{scope_idx}"));
            let cfg_id: ConfigurationId = id("configuration", &format!("cfg-{scope_idx}"));
            let tl_id: cadmpeg_ir::design::ids::ContainerId =
                id("container", &format!("tl-{scope_idx}"));
            let feat_a = feature(&format!("feat-a-{scope_idx}"));
            let feat_b = feature(&format!("feat-b-{scope_idx}"));
            let mut f_a = unresolved(
                &format!("feat-a-{scope_idx}"),
                cadmpeg_ir::design::feature::OperationFamily::Extrude,
            );
            f_a.id = feat_a.clone();
            let mut f_b = unresolved(
                &format!("feat-b-{scope_idx}"),
                cadmpeg_ir::design::feature::OperationFamily::Fillet,
            );
            f_b.id = feat_b.clone();
            ir.design.features.push(f_a);
            ir.design.features.push(f_b);

            ir.model.product_definitions.push(ProductDefinition {
                kind: Some(ProductDefinitionKind::Part),
                bodies: vec![body_id.clone()],
                ..ProductDefinition::new(scope_id.clone(), Storage::Embedded)
            });

            let mut cfg = configuration(&format!("cfg-{scope_idx}"), None);
            cfg.id = cfg_id.clone();
            cfg.scope = scope_id.clone();
            ir.design.configurations.push(cfg);

            ir.design.containers.push(Container::Ordered {
                name: None,
                id: tl_id.clone(),
                kind: OrderedKind::Timeline,
                members: vec![
                    Member::Feature(feat_a.clone()),
                    Member::Feature(feat_b.clone()),
                ],
                folders: Vec::new(),
                rollback: Some(Rollback::End),
                placement: None,
            });

            let scope = DesignScope {
                roots: vec![tl_id],
                active_configuration: Some(cfg_id.clone()),
                current: ir.design.scopes[0].current.clone(),
                ..DesignScope::new(scope_id.clone())
            };
            ir.design.scopes.push(scope);

            let mut content_a = stored(StateBase::Current(Position::After(Member::Feature(
                feat_b.clone(),
            ))));
            if scope_idx % 3 == 0 {
                content_a
                    .delta
                    .owners
                    .insert(body_id.clone(), Some(id("definition", "other")));
                content_a.delta.owners.insert(
                    id("body", &format!("missing-{scope_idx}")),
                    Some(id("definition", "part")),
                );
            }
            let mut eval_a = evaluation(
                &format!("eval-a-{scope_idx}"),
                "base",
                Evaluated::State(Position::After(Member::Feature(feat_a))),
                Some(content_a),
            );
            eval_a.scope = scope_id.clone();
            eval_a.configuration = Some(cfg_id.clone());
            ir.design.evaluations.push(eval_a);

            let mut eval_b = evaluation(
                &format!("eval-b-{scope_idx}"),
                "base",
                Evaluated::State(Position::After(Member::Feature(feat_b))),
                Some(StateContent {
                    base: StateBase::Empty,
                    delta: StateDelta::default(),
                }),
            );
            eval_b.scope = scope_id;
            eval_b.configuration = Some(cfg_id);
            eval_b.status = EvaluationStatus::Stale;
            ir.design.evaluations.push(eval_b);
        }
        ir.finalize();

        let run = |workers: usize, max_depth: u64| {
            let arena = DecodeArena::new();
            let mut policy = DecodePolicy::default();
            policy.limits.max_recursion_depth = max_depth;
            let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &policy).unwrap();
            let index = ModelIndex::build(&ir);
            let records = DesignRecords::new(&ir);
            let mut findings: Vec<Finding> = Vec::new();
            let res = check_resolved_states(&ctx, &records, &index, workers, &mut findings);
            (res.is_ok(), findings)
        };

        let (ok_1, findings_1) = run(1, 1024);
        let (ok_n, findings_n) = run(8, 1024);
        assert!(ok_1 && ok_n);
        assert_eq!(findings_1, findings_n);

        let (ref_ok_1, ref_findings_1) = run(1, 1);
        let (ref_ok_n, ref_findings_n) = run(8, 1);
        assert_eq!(ref_ok_1, ref_ok_n);
        assert_eq!(ref_findings_1, ref_findings_n);
    }
}
