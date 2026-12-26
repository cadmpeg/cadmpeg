// SPDX-License-Identifier: Apache-2.0
//! Exact body creation and last-change attribution from cached modeling calls.

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_ir::design::evaluation::{CurrentState, EvaluationStatus};
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::names::{GenerationRole, NameEntry, NameKind, NameTable, TopoName};
use cadmpeg_ir::design::refs::{EntityRef, Member, Position};
use cadmpeg_ir::ids::{BodyId, ProductDefinitionId};
use cadmpeg_ir::CadIr;

use crate::names::{CallKind, CallTable, HistoryNameTable, TouchState};

use super::ids::{step_feature_id, timeline_container_id};
use super::tree::StepNode;

/// Per-step body attribution derived from `ModelerEffects` / `PersistedCalls`.
#[derive(Debug, Default)]
pub(crate) struct StepOutputs {
    /// Current live partitions created by each step node.
    pub(crate) created_by_step: BTreeMap<i64, Vec<i64>>,
    /// Partitions created by each step node that were later consumed or deleted.
    pub(crate) consumed_by_step: BTreeMap<i64, Vec<i64>>,
    /// Current live partitions last modified by each step node.
    pub(crate) last_changed_by_step: BTreeMap<i64, Vec<i64>>,
    /// Exact mapping from `ImportedBodyID` to `PartitionID` when proven.
    pub(crate) import_partitions: BTreeMap<i64, i64>,
    /// Live partition IDs still active at the end of replay.
    pub(crate) live_partitions: BTreeSet<i64>,
}

impl StepOutputs {
    /// Build exact step-to-body attribution from `calls` and `names`.
    pub(crate) fn from_calls(calls: &CallTable, names: Option<&HistoryNameTable>) -> Self {
        let mut out = Self::default();
        if calls.kind == CallKind::None || calls.kind == CallKind::Other {
            return out;
        }

        let mut creator: BTreeMap<i64, i64> = BTreeMap::new();
        let mut last_changer: BTreeMap<i64, i64> = BTreeMap::new();
        let mut seen: BTreeSet<i64> = BTreeSet::new();
        let removed = calls.removed_partitions();

        for record in &calls.records {
            let step_id = record.key.node_id;
            match calls.kind {
                CallKind::ModelerEffects | CallKind::PersistedCalls3 => {
                    for &(pid, mark) in &record.partitions {
                        seen.insert(pid);
                        if mark != -1 {
                            creator.entry(pid).or_insert(step_id);
                            last_changer.insert(pid, step_id);
                        }
                    }
                    if calls.kind == CallKind::PersistedCalls3 {
                        for entry in &record.record_entries {
                            seen.insert(entry.partition_id);
                        }
                    }
                    if record.op_name.as_deref() == Some("MaterializeImportedBodies") {
                        if let Some(table) = names {
                            for &(pid, name_id) in &record.record_first_names {
                                if let Some((_, imported_id)) =
                                    table.unwrap_import_body_name(name_id)
                                {
                                    out.import_partitions.insert(imported_id, pid);
                                }
                            }
                        }
                    }
                }
                CallKind::PersistedCalls5 | CallKind::PersistedCalls6 => {
                    for entry in &record.created {
                        seen.insert(entry.partition_id);
                        creator.entry(entry.partition_id).or_insert(step_id);
                        last_changer.insert(entry.partition_id, step_id);
                        if record.op_name.as_deref() == Some("MaterializeImportedBodies") {
                            out.import_partitions
                                .insert(entry.first_id, entry.partition_id);
                        }
                    }
                    for &(pid, state) in &record.partition_states {
                        seen.insert(pid);
                        if state == TouchState::Changed {
                            creator.entry(pid).or_insert(step_id);
                            last_changer.insert(pid, step_id);
                        }
                    }
                    for entry in &record.touched {
                        seen.insert(entry.partition_id);
                        if entry.state == TouchState::Changed {
                            creator.entry(entry.partition_id).or_insert(step_id);
                            last_changer.insert(entry.partition_id, step_id);
                        }
                    }
                    for entry in &record.forked {
                        seen.insert(entry.new_partition_id);
                        creator.entry(entry.new_partition_id).or_insert(step_id);
                        last_changer.insert(entry.new_partition_id, step_id);
                    }
                }
                CallKind::None | CallKind::Other => {}
            }
        }

        let mut created_sets: BTreeMap<i64, BTreeSet<i64>> = BTreeMap::new();
        let mut consumed_sets: BTreeMap<i64, BTreeSet<i64>> = BTreeMap::new();
        let mut changed_sets: BTreeMap<i64, BTreeSet<i64>> = BTreeMap::new();
        for pid in seen {
            if !removed.contains(&pid) {
                out.live_partitions.insert(pid);
                if let Some(&step_id) = creator.get(&pid) {
                    created_sets.entry(step_id).or_default().insert(pid);
                }
                if let Some(&step_id) = last_changer.get(&pid) {
                    changed_sets.entry(step_id).or_default().insert(pid);
                }
            } else if let Some(&step_id) = creator.get(&pid) {
                consumed_sets.entry(step_id).or_default().insert(pid);
            }
        }
        out.created_by_step = created_sets
            .into_iter()
            .map(|(k, v)| (k, v.into_iter().collect()))
            .collect();
        out.consumed_by_step = consumed_sets
            .into_iter()
            .map(|(k, v)| (k, v.into_iter().collect()))
            .collect();
        out.last_changed_by_step = changed_sets
            .into_iter()
            .map(|(k, v)| (k, v.into_iter().collect()))
            .collect();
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
    /// `bodies_by_partition`.
    pub(crate) fn bodies_for_step(
        &self,
        step_id: i64,
        bodies_by_partition: &BTreeMap<i64, BodyId>,
    ) -> Vec<BodyId> {
        let Some(pids) = self.created_by_step.get(&step_id) else {
            return Vec::new();
        };
        let mut out = Vec::new();
        for pid in pids {
            if let Some(body_id) = bodies_by_partition.get(pid) {
                out.push(body_id.clone());
            }
        }
        out
    }

    /// Resolve the live [`BodyId`] list for a `MaterializeImportedBodies` step
    /// given its ordered `ImportedBodyID` list.
    pub(crate) fn imported_bodies(
        &self,
        imported_ids: &[u64],
        bodies_by_partition: &BTreeMap<i64, BodyId>,
    ) -> Vec<BodyId> {
        let mut out = Vec::new();
        for &imp_id in imported_ids {
            if let Ok(key) = i64::try_from(imp_id) {
                if let Some(pid) = self.import_partitions.get(&key) {
                    if self.live_partitions.contains(pid) {
                        if let Some(body_id) = bodies_by_partition.get(pid) {
                            out.push(body_id.clone());
                        }
                    }
                }
            }
        }
        out
    }

    /// Attach exact created-body names (`TopoName::Generated`) and a single
    /// rollback-position [`CurrentState`] for live bodies resolved in
    /// `bodies_by_partition`, keeping `scope.unproduced` disjoint.
    pub(crate) fn attach_outputs(
        &self,
        steps: &[StepNode],
        step_outputs: &BTreeMap<i64, Vec<BodyId>>,
        import_step_ids: &BTreeSet<i64>,
        bodies_by_partition: &BTreeMap<i64, BodyId>,
        scope_id: &ProductDefinitionId,
        ir: &mut CadIr,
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
            if let Some(pids) = self.last_changed_by_step.get(&step.id) {
                for pid in pids {
                    if let Some(body_id) = bodies_by_partition.get(pid) {
                        if root_bodies.contains(body_id) {
                            current_set.insert(body_id.clone());
                        }
                    }
                }
            }
        }

        let mut names = std::mem::take(&mut ir.design.names).into_entries();
        for step in steps {
            if import_step_ids.contains(&step.id) {
                continue;
            }
            let Some(bodies) = step_outputs.get(&step.id) else {
                continue;
            };
            let feature = step_feature_id(step.id);
            for body_id in bodies {
                if !current_set.contains(body_id) {
                    continue;
                }
                let entry = names
                    .entry(EntityRef::Body(body_id.clone()))
                    .or_insert(NameEntry {
                        name: None,
                        native: None,
                    });
                if entry.name.is_none() {
                    entry.name = Some(TopoName::Generated {
                        kind: NameKind::Body,
                        feature: feature.clone(),
                        role: Some(GenerationRole::Body),
                        generator: None,
                        index: None,
                    });
                }
            }
        }
        ir.design.names = NameTable::from(names);

        let scope = ir.scope_entry(scope_id);
        scope.unproduced = root_bodies
            .iter()
            .filter(|body_id| !current_set.contains(*body_id))
            .cloned()
            .collect();
        scope.current.clear();
        if !current_set.is_empty() {
            scope.current.push(CurrentState {
                at: Position::After(Member::Container(timeline_container_id())),
                bodies: current_set.into_iter().collect(),
                poses: BTreeMap::new(),
                status: EvaluationStatus::Current,
                native_ref: None,
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::names::{CallCreated, CallForked, CallKey, CallRecord, CallTouched};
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

    fn mk_step(id: i64, order_index: usize, op_name: &str) -> StepNode {
        StepNode {
            id,
            order_index,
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
            kind: CallKind::PersistedCalls5,
            slot1_frame: None,
            frames: Vec::new(),
            partitions: Vec::new(),
            partition_states: Vec::new(),
            record_first_names: Vec::new(),
            record_entries: Vec::new(),
            touched: Vec::new(),
            created: Vec::new(),
            forked: Vec::new(),
            placements: Vec::new(),
            complete_tags: true,
        }
    }

    #[test]
    fn tracks_live_created_last_changed_deleted_and_imported_outputs() {
        let mut r_imp = mk_record(10, "MaterializeImportedBodies");
        r_imp.created.push(CallCreated {
            first_id: 9,
            partition_id: 100,
            field2: None,
            tag: 1,
        });
        let mut r_ext = mk_record(20, "Extrude");
        r_ext.created.push(CallCreated {
            first_id: 1,
            partition_id: 200,
            field2: None,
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
        let mut r_dead_create = mk_record(5, "Extrude");
        r_dead_create.created.push(CallCreated {
            first_id: 2,
            partition_id: 400,
            field2: None,
            tag: 4,
        });

        let calls = CallTable {
            kind: CallKind::PersistedCalls5,
            records: vec![r_dead_create, r_imp, r_ext, r_mod, r_del],
            step_ops: BTreeMap::new(),
            step_names: BTreeMap::new(),
            import_transforms: BTreeMap::new(),
            scan_capped: false,
        };
        let outputs = StepOutputs::from_calls(&calls, None);
        assert_eq!(outputs.import_partitions.get(&9), Some(&100));
        assert!(outputs.live_partitions.contains(&100));
        assert!(outputs.live_partitions.contains(&200));
        assert!(outputs.live_partitions.contains(&300));
        assert!(!outputs.live_partitions.contains(&400));
        assert_eq!(outputs.created_by_step.get(&20), Some(&vec![200]));
        assert_eq!(outputs.consumed_by_step.get(&5), Some(&vec![400]));
        assert_eq!(outputs.output_state_for_step(5), Some("consumed"));
        assert_eq!(outputs.output_state_for_step(20), None);
        assert_eq!(outputs.last_changed_by_step.get(&30), Some(&vec![200, 300]));

        let b100 = test_body_id("b100");
        let b200 = test_body_id("b200");
        let b300 = test_body_id("b300");
        let map = BTreeMap::from([
            (100, b100.clone()),
            (200, b200.clone()),
            (300, b300.clone()),
        ]);
        assert_eq!(outputs.imported_bodies(&[9], &map), vec![b100]);

        let steps = [
            mk_step(10, 0, "MaterializeImportedBodies"),
            mk_step(20, 1, "Extrude"),
            mk_step(30, 2, "Transform"),
        ];
        let mut ir = CadIr::empty();
        let scope_id = super::super::ensure_root_scope(&mut ir);
        ir.model.product_definitions[0].bodies =
            vec![b200.clone(), b300.clone()].into_iter().collect();
        let step_out_map = BTreeMap::from([(20, vec![b200.clone()]), (30, vec![b300.clone()])]);
        let imports = BTreeSet::from([10]);
        outputs.attach_outputs(&steps, &step_out_map, &imports, &map, &scope_id, &mut ir);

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
        assert_eq!(ir.design.scopes[0].current[0].bodies, vec![b200, b300]);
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
            kind: CallKind::PersistedCalls5,
            records: vec![r1, r2],
            step_ops: BTreeMap::new(),
            step_names: BTreeMap::new(),
            import_transforms: BTreeMap::new(),
            scan_capped: false,
        };
        let outputs = StepOutputs::from_calls(&calls, None);
        assert!(outputs.live_partitions.contains(&500));
        assert!(!outputs.live_partitions.contains(&600));
        assert_eq!(outputs.created_by_step.get(&20), Some(&vec![500]));
        assert_eq!(outputs.last_changed_by_step.get(&20), Some(&vec![500]));
    }
}
