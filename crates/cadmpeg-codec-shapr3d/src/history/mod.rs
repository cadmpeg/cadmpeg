// SPDX-License-Identifier: Apache-2.0
//! `Shapr3D` parametric modeling history decoder (`HistoryTreeNodes`).

pub(crate) mod dispatch;
pub(crate) mod ids;
pub(crate) mod json_nodes;
pub(crate) mod mp_nodes;
pub(crate) mod ops_bodies;
pub(crate) mod ops_faces;
#[cfg(test)]
mod ops_tests;
pub(crate) mod refs;
pub(crate) mod tree;
pub(crate) mod value;

use std::collections::BTreeMap;

use cadmpeg_ir::design::container::{Container, OrderedKind};
use cadmpeg_ir::design::feature::Feature;
use cadmpeg_ir::design::refs::Member;
use cadmpeg_ir::design::scope::DesignScope;
use cadmpeg_ir::products::{ExternalDocument, ProductDefinition};
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::CadIr;

use crate::loss::Shapr3dLossCode;
use crate::names::{CallTable, HistoryNameTable, ReplayResult};
use crate::sqlite::SqliteDb;

use self::dispatch::{decode_step, HistoryContext};
use self::ids::{root_definition_id, timeline_container_id};
use self::refs::{load_active_partitions, TopologyResolver};
use self::tree::HistoryTree;

/// Decode `HistoryTreeNodes` into CADIR design containers and features using
/// already-loaded `HistoryNames` and call tables so the shared `SQLite` work
/// budget is not consumed twice.
/// Returns `Ok(true)` when a `HistoryTreeNodes` table was present.
pub(crate) fn decode_into(
    db: &SqliteDb<'_>,
    settings: &BTreeMap<String, String>,
    names: &HistoryNameTable,
    calls: Option<&CallTable>,
    replay: Option<&ReplayResult>,
    ir: &mut CadIr,
    losses: &mut Vec<LossNote>,
) -> Result<bool, cadmpeg_core::CodecError> {
    let Some(tree) = HistoryTree::load(db, settings)? else {
        return Ok(false);
    };

    if tree.scan_capped {
        losses.push(
            Shapr3dLossCode::HistoryTreeIncomplete.note(
                "HistoryTreeNodes scan reached the local work cap; timeline may be incomplete",
            ),
        );
    }
    if tree.root_id.is_none() && !tree.nodes.is_empty() {
        losses.push(Shapr3dLossCode::HistoryTreeIncomplete.note(
            "HistoryTreeNodes contains no readable type-0 root node; step order unavailable",
        ));
    }
    for (node_id, reason) in &tree.damaged_nodes {
        losses.push(
            Shapr3dLossCode::HistoryNodeDamaged
                .note(format!("HistoryTreeNodes row {node_id} skipped: {reason}")),
        );
    }
    if !tree.var_defs.is_empty() {
        losses.push(Shapr3dLossCode::HistoryVariablesPending.note(format!(
            "{} Shapr3D history variable definition(s) not yet decoded",
            tree.var_defs.len()
        )));
    }

    let active = load_active_partitions(db, replay)?;
    if names.scan_capped() || calls.is_some_and(|table| table.scan_capped) || active.scan_capped {
        losses.push(Shapr3dLossCode::WorkspaceScanCapped.note(
            "history reference or partition scan reached its work bound; references may be incomplete",
        ));
    }
    let refs =
        TopologyResolver::from_history(names, calls, active.partitions, active.imported_bodies);

    let scope_id = ensure_root_scope(ir);
    let unproduced: Vec<_> = ir
        .model
        .product_definitions
        .iter()
        .find(|def| def.id == scope_id)
        .map(|def| def.bodies.clone())
        .unwrap_or_default();
    if !unproduced.is_empty() {
        let scope = ir.scope_entry(&scope_id);
        for body_id in unproduced {
            scope.unproduced.insert(body_id);
        }
    }
    let mut ctx = HistoryContext::new(&tree, names, &refs, scope_id.clone(), losses);
    let mut features: Vec<Feature> = Vec::with_capacity(tree.steps.len());
    let mut members: Vec<Member> = Vec::with_capacity(tree.steps.len());
    for step in &tree.steps {
        let feature = decode_step(&mut ctx, step);
        members.push(Member::Feature(feature.id.clone()));
        features.push(feature);
    }

    if !members.is_empty() || tree.root_id.is_some() {
        let container_id = timeline_container_id();
        ir.design.containers.push(Container::Ordered {
            id: container_id.clone(),
            name: None,
            kind: OrderedKind::Timeline,
            members,
            folders: Vec::new(),
            rollback: None,
            placement: None,
        });
        ir.design.features.extend(features);
        let scope = ir.scope_entry(&scope_id);
        if !scope.roots.contains(&container_id) {
            scope.roots.push(container_id);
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
        .map_or_else(root_definition_id, |def| def.id.clone());
    if !ir.model.product_definitions.iter().any(|def| def.id == id) {
        ir.model.product_definitions.push(ProductDefinition::root(
            id.clone(),
            ExternalDocument::default(),
        ));
    }
    ir.design.scopes.push(DesignScope::new(id.clone()));
    id
}
