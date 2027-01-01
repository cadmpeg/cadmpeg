// SPDX-License-Identifier: Apache-2.0
//! `Shapr3D` parametric modeling history decoder (`HistoryTreeNodes`).

#[cfg(test)]
mod core_ops_tests;
pub(crate) mod dispatch;
pub(crate) mod expr;
pub(crate) mod ids;
pub(crate) mod json_nodes;
pub(crate) mod mp_nodes;
pub(crate) mod ops;
pub(crate) mod ops_bodies;
pub(crate) mod ops_faces;
#[cfg(test)]
mod ops_tests;
pub(crate) mod outputs;
pub(crate) mod refs;
pub(crate) mod tree;
pub(crate) mod value;

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_ir::design::container::Container;
use cadmpeg_ir::design::feature::{Feature, FeatureOperation};
use cadmpeg_ir::design::ids::{ContainerId, FeatureId, SketchId};
use cadmpeg_ir::design::names::{NameEntry, NameTable};
use cadmpeg_ir::design::refs::{EntityRef, Member};
use cadmpeg_ir::ids::{BodyId, FaceId};
use cadmpeg_ir::products::ProductDefinition;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::CadIr;
use cadmpeg_ir::ExternalDocument;

use crate::loss::Shapr3dLossCode;
use crate::names::{self, CallTable, HistoryNameTable, ReplayResult, StepOrder};
use crate::sqlite::SqliteDb;

use self::dispatch::{decode_step, HistoryContext, OutputCtx};
use self::expr::build_variable_scope;
use self::ids::timeline_container_id;
use self::outputs::StepOutputs;
use self::refs::{PartitionTopology, TopologyResolver};
use self::tree::HistoryTree;
use self::value::insert_native_option;

/// Parameters bundling preloaded workspace tables and live body topologies
/// passed into [`decode_into`].
pub(crate) struct HistoryInputs<'a> {
    pub(crate) names: &'a HistoryNameTable,
    pub(crate) calls: Option<&'a CallTable>,
    pub(crate) replay: Option<&'a ReplayResult>,
    pub(crate) bodies_by_instance: &'a BTreeMap<(i64, i64), BodyId>,
    pub(crate) partition_topologies: &'a BTreeMap<i64, PartitionTopology>,
    pub(crate) imported_topologies: &'a BTreeMap<i64, (BodyId, PartitionTopology)>,
}

/// The call table of the workspace, ranked by the steps of its history tree.
pub(crate) fn read_calls(db: &SqliteDb<'_>) -> Result<CallTable, cadmpeg_core::CodecError> {
    let mut steps = StepOrder {
        order: Vec::new(),
        ops: BTreeMap::new(),
        scan_capped: false,
    };
    if let Some(tree) = HistoryTree::load(db, &BTreeMap::new())? {
        steps.scan_capped = tree.scan_capped;
        for (id, op_name) in tree.ranked {
            steps.order.push(id);
            if let Some(op_name) = op_name {
                steps.ops.insert(id, op_name);
            }
        }
    }
    names::read_calls(db, steps)
}

/// Decode `HistoryTreeNodes` into CADIR design containers, parameters, and
/// features using already-loaded `HistoryNames`, call tables, and replay state
/// so the shared `SQLite` work budget is not consumed twice.
/// Returns `Ok(true)` when a `HistoryTreeNodes` table was present.
pub(crate) fn decode_into(
    db: &SqliteDb<'_>,
    settings: &BTreeMap<String, String>,
    inputs: &HistoryInputs<'_>,
    ir: &mut CadIr,
    losses: &mut Vec<LossNote>,
) -> Result<bool, cadmpeg_core::CodecError> {
    let Some(tree) = HistoryTree::load(db, settings)? else {
        return Ok(false);
    };

    let encoding_label = match tree.encoding {
        Some(tree::HistoryEncoding::Json) => "JSON",
        Some(tree::HistoryEncoding::MessagePack) => "MessagePack",
        None => "unknown-encoding",
    };
    if tree.scan_capped {
        losses.push(Shapr3dLossCode::HistoryTreeIncomplete.note(format!(
            "{encoding_label} HistoryTreeNodes scan reached the local work cap; timeline may be incomplete"
        )));
    }
    if tree.root_id.is_none() && !tree.nodes.is_empty() {
        losses.push(Shapr3dLossCode::HistoryTreeIncomplete.note(format!(
            "{encoding_label} HistoryTreeNodes contains no readable type-0 root node; step order unavailable"
        )));
    }
    if tree.suppression_unread {
        losses.push(Shapr3dLossCode::HistoryTreeIncomplete.note(
            "Settings.HistorySuppressedNodes does not read in full; a suppressed step can be stated as active",
        ));
    }
    for (node_id, reason) in &tree.damaged_nodes {
        losses.push(
            Shapr3dLossCode::HistoryNodeDamaged
                .note(format!("HistoryTreeNodes row {node_id} skipped: {reason}")),
        );
    }

    let names = inputs.names;
    let calls = inputs.calls;
    let replay = inputs.replay;
    let bodies_by_instance = inputs.bodies_by_instance;

    if names.scan_capped() || names.dedup_capped() {
        losses.push(Shapr3dLossCode::HistoryTreeIncomplete.note(
            "HistoryNames scan or deduplication reached its local cap; references may be incomplete",
        ));
    }
    if calls.is_some_and(|table| table.scan_capped) {
        losses.push(Shapr3dLossCode::HistoryTreeIncomplete.note(
            "cached modeling call scan reached the local work cap; outputs may be incomplete",
        ));
    }
    let step_outputs = replay.map(StepOutputs::from_replay);

    let extrude_steps: BTreeSet<i64> = tree
        .steps
        .iter()
        .filter(|step| step.op_name == "Extrude")
        .map(|step| step.id)
        .collect();
    let refs = TopologyResolver::from_history(
        names,
        calls,
        inputs.partition_topologies,
        inputs.imported_topologies,
        &extrude_steps,
    );

    let scope_id = ensure_root_scope(ir);
    let vars = build_variable_scope(&tree, &scope_id, losses);
    let mut ctx = HistoryContext::new(
        &tree,
        names,
        &refs,
        scope_id.clone(),
        &vars,
        &OutputCtx {
            outputs: step_outputs.as_ref(),
            bodies_by_instance,
        },
        losses,
    );
    let sketch_owners: BTreeMap<SketchId, FeatureId> = ir
        .design
        .sketches
        .iter()
        .map(|sketch| (sketch.id.clone(), sketch.owner.clone()))
        .collect();
    let mut claimed_sketches: BTreeSet<SketchId> = BTreeSet::new();
    let mut promoted_feature_ids: BTreeSet<FeatureId> = BTreeSet::new();
    let mut features: Vec<Feature> = Vec::with_capacity(tree.steps.len());
    let mut members: Vec<Member> = Vec::with_capacity(tree.steps.len());
    let mut import_step_ids: BTreeSet<i64> = BTreeSet::new();
    let mut step_output_map: BTreeMap<i64, Vec<BodyId>> = BTreeMap::new();
    for step in &tree.steps {
        if step.op_name == "MaterializeImportedBodies" {
            import_step_ids.insert(step.id);
        }
        let mut feature = decode_step(&mut ctx, step);
        if let Some(state) = step_outputs
            .as_ref()
            .and_then(|out| out.output_state_for_step(step.id))
        {
            if let Some(native_options) = feature.definition.operation.native_options_mut() {
                insert_native_option(
                    native_options,
                    "output_state",
                    cadmpeg_ir::design::options::NativeOption::text(state),
                );
            }
        }
        if let FeatureOperation::Sketch(sketch_id) = &feature.definition.operation {
            if let Some(owner) = sketch_owners.get(sketch_id) {
                if claimed_sketches.insert(sketch_id.clone()) {
                    feature.id = owner.clone();
                    promoted_feature_ids.insert(owner.clone());
                } else {
                    let native = self::dispatch::emit_native_step(
                        &ctx,
                        step,
                        "duplicate MaterializeSketchPlane claim for the same SketchID",
                    );
                    ctx.losses.extend(native.extra_losses);
                    feature.definition.operation = native.operation;
                }
            }
        }
        if let Some(bodies) = ctx.outputs_for_step(step.id) {
            step_output_map.insert(step.id, bodies.to_vec());
        }
        members.push(Member::Feature(feature.id.clone()));
        features.push(feature);
    }
    let extra_params = ctx.extra_params;
    let generated_face_names = refs.take_generated_face_names();

    if !promoted_feature_ids.is_empty() {
        ir.design
            .features
            .retain(|f| !promoted_feature_ids.contains(&f.id));
        let mut empty_containers: BTreeSet<ContainerId> = BTreeSet::new();
        for container in &mut ir.design.containers {
            if let Container::Unordered {
                id,
                members: container_members,
                ..
            } = container
            {
                container_members.retain(|member| {
                    !matches!(member, Member::Feature(fid) if promoted_feature_ids.contains(fid))
                });
                if container_members.is_empty() {
                    empty_containers.insert(id.clone());
                }
            }
        }
        if !empty_containers.is_empty() {
            ir.design.containers.retain(|container| {
                let id = match container {
                    Container::Ordered { id, .. }
                    | Container::Unordered { id, .. }
                    | Container::Unstated { id, .. } => id,
                };
                !empty_containers.contains(id)
            });
            let scope = ir.scope_entry(&scope_id);
            scope.roots.retain(|cid| !empty_containers.contains(cid));
        }
    }

    if !vars.parameters.is_empty() || !extra_params.is_empty() {
        ir.design.parameters.extend(vars.parameters);
        ir.design.parameters.extend(extra_params);
    }

    if !generated_face_names.is_empty() {
        let live_faces: BTreeSet<FaceId> = ir
            .geometry
            .faces
            .iter()
            .map(|face| face.id.clone())
            .collect();
        let mut names_table = std::mem::take(&mut ir.design.names).into_entries();
        let mut ambiguous = 0_usize;
        for (face_id, topo_name) in generated_face_names {
            if !live_faces.contains(&face_id) {
                continue;
            }
            let Some(topo_name) = topo_name else {
                ambiguous += 1;
                continue;
            };
            let entry = names_table
                .entry(EntityRef::Face(face_id))
                .or_insert(NameEntry::new());
            if entry.name.is_none() {
                entry.name = Some(topo_name);
            }
        }
        ir.design.names = NameTable::from(names_table);
        if ambiguous > 0 {
            losses.push(Shapr3dLossCode::DesignNameAmbiguous.note(format!(
                "{ambiguous} face(s) that the history claims as the generated face of two \
                 different extrusions or roles are stated without that name"
            )));
        }
    }

    if !members.is_empty() || tree.root_id.is_some() {
        let container_id = timeline_container_id();
        ir.design.features.extend(features);
        ir.add_scope_timeline_members(
            &scope_id,
            container_id.clone(),
            None,
            members,
            Vec::new(),
            None,
        );
        if let Some(outputs) = step_outputs.as_ref() {
            losses.extend(outputs.attach_outputs(
                &tree.steps,
                &step_output_map,
                &import_step_ids,
                bodies_by_instance,
                &scope_id,
                ir,
            ));
        }
    }

    Ok(true)
}

/// Ensure a root product definition and matching design scope exist for the
/// single-part `Shapr3D` workspace.
pub(crate) fn ensure_root_scope(ir: &mut CadIr) -> cadmpeg_ir::ids::ProductDefinitionId {
    if let Some(existing) = ir.design.scopes.first() {
        return existing.definition.clone();
    }
    let id = ir
        .model
        .product_definitions
        .first()
        .map_or_else(crate::ids::root_definition_id, |def| def.id.clone());
    if !ir.model.product_definitions.iter().any(|def| def.id == id) {
        ir.model.product_definitions.push(ProductDefinition::root(
            id.clone(),
            ExternalDocument::default(),
        ));
    }
    ir.scope_entry(&id);
    id
}
