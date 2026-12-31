// SPDX-License-Identifier: Apache-2.0
//! Exact body creation and last-change attribution derived from the shared
//! modeling call replay.

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_ir::design::evaluation::{CurrentState, EvaluationStatus};
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::refs::{EntityRef, Member, Position};
use cadmpeg_ir::ids::{BodyId, ProductDefinitionId};
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::CadIr;

use crate::loss::Shapr3dLossCode;

use crate::names::ReplayResult;

use super::ids::{step_feature_id, timeline_container_id};
use super::tree::StepNode;

/// Per-step live body attribution derived from [`ReplayResult`].
#[derive(Debug, Default)]
pub(crate) struct StepOutputs {
    /// Current live `(partition_id, tag)` instances created by each step node.
    pub(crate) created_by_step: BTreeMap<i64, Vec<(i64, i64)>>,
    /// `(partition_id, tag)` instances created by each step node that were later consumed or deleted.
    pub(crate) consumed_by_step: BTreeMap<i64, Vec<(i64, i64)>>,
    /// Current live `(partition_id, tag)` instances last modified by each step node.
    pub(crate) last_changed_by_step: BTreeMap<i64, Vec<(i64, i64)>>,
    /// Live non-copy `(partition_id, tag)` instances keyed by `ImportedBodyID`.
    pub(crate) import_instances: BTreeMap<i64, Vec<(i64, i64)>>,
    /// `ImportedBodyID` values that were removed or consumed with no live non-copy instance left.
    pub(crate) removed_imports: BTreeSet<i64>,
}

impl StepOutputs {
    /// Build exact step-to-body attribution from the shared call `replay`.
    pub(crate) fn from_replay(replay: &ReplayResult) -> Self {
        let mut out = Self {
            consumed_by_step: replay.consumed_by_step.clone(),
            removed_imports: replay.removed_imports.clone(),
            ..Self::default()
        };
        for inst in replay.instances.values() {
            let key = (inst.partition_id, inst.tag);
            if let Some(step_id) = inst.created_by_step {
                out.created_by_step.entry(step_id).or_default().push(key);
            }
            if let Some(step_id) = inst.last_changed_by_step {
                out.last_changed_by_step
                    .entry(step_id)
                    .or_default()
                    .push(key);
            }
            if inst.copied_by.is_none() {
                if let Some(imp_id) = inst.import_body_id {
                    out.import_instances.entry(imp_id).or_default().push(key);
                }
            }
        }
        out
    }

    /// Return `"consumed"` or `"partially_consumed"` when outputs created by
    /// `step_id` were consumed or deleted by later steps.
    pub(crate) fn output_state_for_step(&self, step_id: i64) -> Option<&'static str> {
        let consumed = self.consumed_by_step.get(&step_id).map_or(0, Vec::len);
        if consumed == 0 {
            return None;
        }
        let live = self.created_by_step.get(&step_id).map_or(0, Vec::len);
        if live == 0 {
            Some("consumed")
        } else {
            Some("partially_consumed")
        }
    }

    /// Resolve the live [`BodyId`] list attributed to `step_id` against
    /// `bodies_by_instance`.
    pub(crate) fn bodies_for_step(
        &self,
        step_id: i64,
        bodies_by_instance: &BTreeMap<(i64, i64), BodyId>,
    ) -> Vec<BodyId> {
        let Some(instances) = self.created_by_step.get(&step_id) else {
            return Vec::new();
        };
        let mut out = Vec::new();
        let mut seen = BTreeSet::new();
        for key in instances {
            if let Some(body_id) = bodies_by_instance.get(key) {
                if seen.insert(body_id.clone()) {
                    out.push(body_id.clone());
                }
            }
        }
        out
    }

    /// Resolve the live [`BodyId`] list for a `MaterializeImportedBodies` step
    /// given its ordered `ImportedBodyID` list, listing each body once in
    /// first-seen order.
    pub(crate) fn imported_bodies(
        &self,
        imported_ids: &[u64],
        bodies_by_instance: &BTreeMap<(i64, i64), BodyId>,
    ) -> Vec<BodyId> {
        let mut out = Vec::new();
        let mut seen = BTreeSet::new();
        for &imp_id in imported_ids {
            if let Ok(key) = i64::try_from(imp_id) {
                if let Some(instances) = self.import_instances.get(&key) {
                    for inst_key in instances {
                        if let Some(body_id) = bodies_by_instance.get(inst_key) {
                            if seen.insert(body_id.clone()) {
                                out.push(body_id.clone());
                            }
                        }
                    }
                }
            }
        }
        out
    }

    /// Return the subset of `imported_ids` known to have been deleted or used up.
    pub(crate) fn removed_imported_ids(&self, imported_ids: &[u64]) -> Vec<u64> {
        imported_ids
            .iter()
            .copied()
            .filter(|&imp_id| {
                i64::try_from(imp_id).is_ok_and(|key| self.removed_imports.contains(&key))
            })
            .collect()
    }

    /// Attach exact created-body names (`TopoName::Generated`) and a single
    /// rollback-position [`CurrentState`] for live bodies resolved in
    /// `bodies_by_instance`, keeping `scope.unproduced` disjoint.
    pub(crate) fn attach_outputs(
        &self,
        steps: &[StepNode],
        step_outputs: &BTreeMap<i64, Vec<BodyId>>,
        import_step_ids: &BTreeSet<i64>,
        bodies_by_instance: &BTreeMap<(i64, i64), BodyId>,
        scope_id: &ProductDefinitionId,
        ir: &mut CadIr,
        losses: &mut Vec<LossNote>,
    ) {
        let root_bodies: BTreeSet<BodyId> = ir
            .model
            .product_definitions
            .iter()
            .find(|def| &def.id == scope_id)
            .map(|def| def.bodies.iter().cloned().collect())
            .unwrap_or_default();

        let mut current_set: BTreeSet<BodyId> = BTreeSet::new();
        for feature in &ir.design.features {
            if let FeatureOperation::Stored {
                bodies: Some(list), ..
            } = &feature.definition.operation
            {
                for body_id in list {
                    if root_bodies.contains(body_id) {
                        current_set.insert(body_id.clone());
                    }
                }
            }
        }
        for step in steps {
            if let Some(bodies) = step_outputs.get(&step.id) {
                for body_id in bodies {
                    if root_bodies.contains(body_id) {
                        current_set.insert(body_id.clone());
                    }
                }
            }
            if let Some(instances) = self.last_changed_by_step.get(&step.id) {
                for key in instances {
                    if let Some(body_id) = bodies_by_instance.get(key) {
                        if root_bodies.contains(body_id) {
                            current_set.insert(body_id.clone());
                        }
                    }
                }
            }
        }

        let claims = steps
            .iter()
            .filter(|step| !import_step_ids.contains(&step.id))
            .flat_map(|step| {
                let feature = step_feature_id(step.id);
                let bodies = step_outputs.get(&step.id).into_iter().flatten();
                bodies
                    .filter(|body| current_set.contains(*body))
                    .map(move |body| (body.clone(), feature.clone()))
            })
            .collect::<Vec<_>>();
        let claimed: BTreeSet<BodyId> = claims.iter().map(|(body, _)| body.clone()).collect();
        ir.design.names.name_produced_bodies(claims);
        let entries = ir.design.names.entries();
        let ambiguous = claimed
            .into_iter()
            .filter(|body| {
                entries
                    .get(&EntityRef::Body(body.clone()))
                    .is_none_or(|entry| entry.name.is_none())
            })
            .count();
        if ambiguous > 0 {
            losses.push(Shapr3dLossCode::DesignNameAmbiguous.note(format!(
                "{ambiguous} body(ies) that two history steps create have no name from the \
                 history"
            )));
        }

        {
            let scope = ir.scope_entry(scope_id);
            scope.current.clear();
            if !current_set.is_empty() {
                scope.current.push(CurrentState {
                    bodies: current_set.into_iter().collect(),
                    ..CurrentState::new(
                        Position::After(Member::Container(timeline_container_id())),
                        EvaluationStatus::Current,
                    )
                });
            }
        }
        let unproduced = ir
            .design
            .scopes
            .iter()
            .find(|scope| &scope.definition == scope_id)
            .map(|scope| ir.unproduced_bodies(scope))
            .unwrap_or_default();
        ir.scope_entry(scope_id).unproduced = unproduced;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::names::{
        replay_instances, CallCreated, CallForked, CallKey, CallKind, CallRecord, CallTable,
        CallTouched, HistoryNameTable, PlacementOp, TouchState,
    };
    use cadmpeg_ir::design::names::{GenerationRole, NameEntry, NameKind, TopoName};
    use cadmpeg_ir::identity_component;
    use cadmpeg_ir::ids::IdentityNamespace;

    fn test_body_id(key: &str) -> BodyId {
        let fmt = cadmpeg_ir::format_id!(crate::dialect::registry_ids::FORMAT);
        let ns = IdentityNamespace::from_components(
            fmt,
            &identity_component!("p1"),
            &identity_component!("body"),
        );
        BodyId::compose(&ns, cadmpeg_ir::ids::IdentityKey::try_new(key).unwrap())
    }

    fn mk_step(id: i64, op_name: &str) -> StepNode {
        StepNode {
            id,
            version: Some(72),
            secondary_version: Some(72),
            step_name: op_name.to_owned(),
            op_name: op_name.to_owned(),
            params: Vec::new(),
            suppressed: false,
        }
    }

    fn mk_record(node_id: i64, op_name: &str) -> CallRecord {
        CallRecord {
            key: CallKey {
                node_id,
                indices: vec![0],
            },
            op_name: Some(op_name.to_owned()),
            kind: CallKind::PersistedCalls6,
            partitions: Vec::new(),
            partition_states: Vec::new(),
            record_entries: Vec::new(),
            touched: Vec::new(),
            created: Vec::new(),
            forked: Vec::new(),
            placements: Vec::new(),
        }
    }

    #[test]
    fn tracks_live_created_last_changed_deleted_removed_and_shared_outputs() {
        let mut r_dead_create = mk_record(5, "Extrude");
        r_dead_create.created.push(CallCreated {
            first_id: 2,
            partition_id: 400,
            tag: 4,
        });
        let mut r_imp = mk_record(10, "MaterializeImportedBodies");
        r_imp.created.push(CallCreated {
            first_id: 9,
            partition_id: 100,
            tag: 1,
        });
        r_imp.created.push(CallCreated {
            first_id: 10,
            partition_id: 100,
            tag: 5,
        });
        r_imp.created.push(CallCreated {
            first_id: 11,
            partition_id: 500,
            tag: 6,
        });
        let mut r_ext = mk_record(20, "Extrude");
        r_ext.created.push(CallCreated {
            first_id: 1,
            partition_id: 200,
            tag: 2,
        });
        let mut r_mod = mk_record(30, "Transform");
        r_mod.touched.push(CallTouched {
            tag: 2,
            partition_id: 200,
            state: TouchState::Changed,
            own_body_name: None,
            joined_tags: Vec::new(),
            tags: Vec::new(),
            name_ids: Vec::new(),
        });
        r_mod.forked.push(CallForked {
            tag: 3,
            new_partition_id: 300,
        });
        r_mod.placements.push(PlacementOp::Copy {
            tag: 7,
            from_tag: 1,
        });
        let mut r_del = mk_record(40, "Delete");
        r_del.partition_states.push((400, TouchState::UsedUp));
        r_del.touched.push(CallTouched {
            tag: 4,
            partition_id: 400,
            state: TouchState::UsedUp,
            own_body_name: None,
            joined_tags: Vec::new(),
            tags: Vec::new(),
            name_ids: Vec::new(),
        });
        r_del.placements.push(PlacementOp::Remove { tag: 6 });

        let calls = CallTable {
            records: vec![r_dead_create, r_imp, r_ext, r_mod, r_del],
            import_transforms: BTreeMap::new(),
            unreadable_import_transforms: BTreeSet::new(),
            scan_capped: false,
        };
        let replay = replay_instances(&calls, &HistoryNameTable::default()).unwrap();
        assert!(replay.deleted_partitions.contains(&400));
        assert!(replay.deleted_partitions.contains(&500));
        let outputs = StepOutputs::from_replay(&replay);
        assert_eq!(outputs.removed_imported_ids(&[9, 10, 11]), vec![11]);
        assert_eq!(outputs.consumed_by_step.get(&5), Some(&vec![(400, 4)]));
        assert_eq!(outputs.output_state_for_step(5), Some("consumed"));
        assert_eq!(
            outputs.output_state_for_step(10),
            Some("partially_consumed")
        );
        assert_eq!(outputs.output_state_for_step(20), None);

        let b100_1 = test_body_id("b100t1");
        let b100_5 = test_body_id("b100t5");
        let b100_7 = test_body_id("b100t7");
        let b200 = test_body_id("b200");
        let b300 = test_body_id("b300");
        let map = BTreeMap::from([
            ((100, 1), b100_1.clone()),
            ((100, 5), b100_5.clone()),
            ((100, 7), b100_7.clone()),
            ((200, 2), b200.clone()),
            ((300, 3), b300.clone()),
        ]);
        assert_eq!(
            outputs.imported_bodies(&[9, 10, 9, 11], &map),
            vec![b100_1.clone(), b100_5]
        );
        let shared_map = BTreeMap::from([((100, 1), b100_1.clone()), ((100, 5), b100_1.clone())]);
        assert_eq!(
            outputs.imported_bodies(&[10, 9, 10], &shared_map),
            vec![b100_1]
        );
        assert_eq!(outputs.bodies_for_step(20, &map), vec![b200.clone()]);
        assert_eq!(
            outputs.bodies_for_step(30, &map),
            vec![b300.clone(), b100_7.clone()]
        );

        let steps = [
            mk_step(10, "MaterializeImportedBodies"),
            mk_step(20, "Extrude"),
            mk_step(30, "Transform"),
        ];
        let mut ir = CadIr::empty();
        let scope_id = super::super::ensure_root_scope(&mut ir);
        ir.model.product_definitions[0].bodies = vec![b200.clone(), b300.clone(), b100_7.clone()]
            .into_iter()
            .collect();
        let step_out_map = BTreeMap::from([
            (20, vec![b200.clone()]),
            (30, vec![b300.clone(), b100_7.clone()]),
        ]);
        let imports = BTreeSet::from([10]);
        outputs.attach_outputs(
            &steps,
            &step_out_map,
            &imports,
            &map,
            &scope_id,
            &mut ir,
            &mut Vec::new(),
        );

        assert!(matches!(
            ir.design.names.entries().get(&EntityRef::Body(b200.clone())),
            Some(NameEntry {
                name: Some(TopoName::Generated {
                    kind: NameKind::Body,
                    feature,
                    role: Some(GenerationRole::Body),
                    ..
                }),
                ..
            }) if *feature == step_feature_id(20)
        ));
        assert_eq!(ir.design.scopes[0].current.len(), 1);
        let mut cur = ir.design.scopes[0].current[0].bodies.clone();
        cur.sort_by(|a, b| a.as_str().cmp(b.as_str()));
        let mut expected = vec![b100_7, b200, b300];
        expected.sort_by(|a, b| a.as_str().cmp(b.as_str()));
        assert_eq!(cur, expected);
        assert!(ir.design.scopes[0].unproduced.is_empty());
    }

    #[test]
    fn restores_deleted_partition_tracks_untagged_used_up_and_dedups() {
        let mut r1 = mk_record(10, "Extrude");
        r1.partition_states.push((500, TouchState::UsedUp));
        r1.partition_states.push((600, TouchState::UsedUp));
        let mut r2 = mk_record(20, "Transform");
        r2.partition_states.push((500, TouchState::Changed));
        r2.touched.push(CallTouched {
            tag: 1,
            partition_id: 500,
            state: TouchState::Changed,
            own_body_name: None,
            joined_tags: Vec::new(),
            tags: Vec::new(),
            name_ids: Vec::new(),
        });
        r2.touched.push(CallTouched {
            tag: 2,
            partition_id: 500,
            state: TouchState::Changed,
            own_body_name: None,
            joined_tags: Vec::new(),
            tags: Vec::new(),
            name_ids: Vec::new(),
        });
        let calls = CallTable {
            records: vec![r1, r2],
            import_transforms: BTreeMap::new(),
            unreadable_import_transforms: BTreeSet::new(),
            scan_capped: false,
        };
        let replay = crate::names::replay_instances(&calls, &HistoryNameTable::default()).unwrap();
        let outputs = StepOutputs::from_replay(&replay);
        assert!(!replay.deleted_partitions.contains(&500));
        assert!(replay.deleted_partitions.contains(&600));
        assert_eq!(
            outputs.created_by_step.get(&20),
            Some(&vec![(500, 1), (500, 2)])
        );
        assert_eq!(
            outputs.last_changed_by_step.get(&20),
            Some(&vec![(500, 1), (500, 2)])
        );
    }

    #[test]
    fn attach_outputs_uses_spanned_held_unproduced_bodies() {
        use cadmpeg_ir::design::selection::OccurrencePath;
        use cadmpeg_ir::ids::OccurrenceId;
        use cadmpeg_ir::products::{InstanceBodies, Occurrence, ProductDefinition, Storage};
        use cadmpeg_ir::topology::{Body, BodyKind};

        let make_body = |id: &BodyId| Body::new(id.clone(), BodyKind::Solid);

        let current_body = test_body_id("current");
        let pruned_body = test_body_id("pruned");
        let instance_body = test_body_id("instance");
        let child_body = test_body_id("child");

        let mut ir = CadIr::empty();
        let scope_id = super::super::ensure_root_scope(&mut ir);
        let child_def_id = ProductDefinitionId::mint("shapr3d:p1:product_definition#child")
            .expect("child definition id");
        let occ_id = OccurrenceId::mint("shapr3d:p1:occurrence#1").expect("occurrence id");

        ir.geometry.bodies.push(make_body(&current_body));
        ir.geometry.bodies.push(make_body(&instance_body));
        ir.geometry.bodies.push(make_body(&child_body));

        let mut child_def = ProductDefinition::new(child_def_id.clone(), Storage::Embedded);
        child_def.bodies.push(child_body.clone());
        ir.model.product_definitions[0].bodies = vec![current_body.clone(), pruned_body];
        ir.model.product_definitions[0]
            .occurrences
            .push(occ_id.clone());
        ir.model
            .occurrences
            .push(Occurrence::new(occ_id.clone(), child_def_id, None));
        ir.model.product_definitions[0]
            .instance_bodies
            .push(InstanceBodies {
                bodies: vec![instance_body.clone()],
                ..InstanceBodies::new(OccurrencePath::from_iter([occ_id]))
            });
        ir.model.product_definitions.push(child_def);

        let steps = [mk_step(20, "Extrude")];
        let step_out_map = BTreeMap::from([(20, vec![current_body.clone()])]);
        let outputs = StepOutputs::default();
        outputs.attach_outputs(
            &steps,
            &step_out_map,
            &BTreeSet::new(),
            &BTreeMap::new(),
            &scope_id,
            &mut ir,
            &mut Vec::new(),
        );

        assert_eq!(
            ir.design.scopes[0].unproduced,
            BTreeSet::from([child_body, instance_body])
        );
    }

    #[test]
    fn a_body_that_two_steps_create_has_no_name_and_a_loss() {
        let body = test_body_id("shared");
        let mut ir = CadIr::empty();
        let scope_id = super::super::ensure_root_scope(&mut ir);
        ir.model.product_definitions[0].bodies = vec![body.clone()];
        let steps = [mk_step(20, "Extrude"), mk_step(21, "Extrude")];
        let step_out_map = BTreeMap::from([(20, vec![body.clone()]), (21, vec![body.clone()])]);
        let mut losses = Vec::new();

        StepOutputs::default().attach_outputs(
            &steps,
            &step_out_map,
            &BTreeSet::new(),
            &BTreeMap::new(),
            &scope_id,
            &mut ir,
            &mut losses,
        );

        assert!(!ir
            .design
            .names
            .entries()
            .contains_key(&EntityRef::Body(body)));
        assert!(losses
            .iter()
            .any(|loss| Shapr3dLossCode::DesignNameAmbiguous.matches(loss)));
    }
}
