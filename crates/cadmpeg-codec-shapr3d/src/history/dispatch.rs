// SPDX-License-Identifier: Apache-2.0
//! Step operation dispatch table and native fallback builder.
//!
//! Additional operation readers register in [`lookup_op`] and return a
//! [`StepOutcome`] without changing the tree or context signatures.

use std::collections::BTreeMap;

use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::{Feature, FeatureDefinition, FeatureOperation};
use cadmpeg_ir::design::ids::{FeatureId, ParameterId};
use cadmpeg_ir::design::names::{CodecId, CodecName};
use cadmpeg_ir::design::options::{NativeOption, NativeOptions};
use cadmpeg_ir::design::parameter::DesignParameter;
use cadmpeg_ir::ids::{BodyId, ProductDefinitionId};
use cadmpeg_ir::report::loss::LossNote;

use crate::loss::Shapr3dLossCode;
use crate::names::HistoryNameTable;

use super::expr::VariableScope;
use super::ids::{step_feature_id, step_native_ref};
use super::ops;
use super::outputs::StepOutputs;
use super::tree::{HistoryNode, HistoryTree, StepNode};
use super::value::insert_native_option;

/// Reader function converting one modeling step into a CADIR operation.
pub(crate) type OpReader = fn(&mut HistoryContext<'_>, &StepNode) -> StepOutcome;

/// Entry mapping a `Shapr3D` history `functionName` / operation name to its
/// reader function.
pub(crate) struct OpEntry {
    pub(crate) op_name: &'static str,
    pub(crate) reader: OpReader,
}

/// Result returned by an [`OpReader`] for one modeling step.
pub(crate) struct StepOutcome {
    pub(crate) operation: FeatureOperation,
    pub(crate) feature_id: Option<FeatureId>,
    pub(crate) extra_losses: Vec<LossNote>,
}

impl StepOutcome {
    pub(crate) fn new(operation: FeatureOperation) -> Self {
        Self {
            operation,
            feature_id: None,
            extra_losses: Vec::new(),
        }
    }

    pub(crate) fn with_feature_id(mut self, feature_id: FeatureId) -> Self {
        self.feature_id = Some(feature_id);
        self
    }

    pub(crate) fn with_loss(mut self, note: LossNote) -> Self {
        self.extra_losses.push(note);
        self
    }
}

/// Shared context passed to every step reader.
pub(crate) struct HistoryContext<'a> {
    pub(crate) tree: &'a HistoryTree,
    pub(crate) scope_id: ProductDefinitionId,
    pub(crate) params_by_name: BTreeMap<String, ParameterId>,
    pub(crate) step_outputs: BTreeMap<i64, Vec<BodyId>>,
    pub(crate) losses: &'a mut Vec<LossNote>,
    pub(crate) names: Option<&'a HistoryNameTable>,
    pub(crate) vars: &'a VariableScope,
    pub(crate) extra_params: Vec<DesignParameter>,
    pub(crate) outputs: Option<&'a StepOutputs>,
    pub(crate) bodies_by_partition: &'a BTreeMap<i64, BodyId>,
}

impl<'a> HistoryContext<'a> {
    pub(crate) fn new(
        tree: &'a HistoryTree,
        scope_id: ProductDefinitionId,
        vars: &'a VariableScope,
        names: Option<&'a HistoryNameTable>,
        outputs: Option<&'a StepOutputs>,
        bodies_by_partition: &'a BTreeMap<i64, BodyId>,
        losses: &'a mut Vec<LossNote>,
    ) -> Self {
        let mut step_outputs = BTreeMap::new();
        if let Some(step_out) = outputs {
            for step in &tree.steps {
                let bodies = step_out.bodies_for_step(step.id, bodies_by_partition);
                if !bodies.is_empty() {
                    step_outputs.insert(step.id, bodies);
                }
            }
        }
        Self {
            tree,
            scope_id,
            params_by_name: vars.params_by_name.clone(),
            step_outputs,
            losses,
            names,
            vars,
            extra_params: Vec::new(),
            outputs,
            bodies_by_partition,
        }
    }

    /// Look up a step parameter as a literal [`super::value::TypedValue`].
    pub(crate) fn param_literal(
        &self,
        step: &StepNode,
        index: usize,
    ) -> Option<&super::value::TypedValue> {
        let &node_id = step.params.get(index)?;
        self.tree.literal(node_id)
    }

    /// Look up the body outputs attributed to a step node, if exact.
    pub(crate) fn outputs_for_step(&self, node_id: i64) -> Option<&[BodyId]> {
        self.step_outputs.get(&node_id).map(Vec::as_slice)
    }

    /// Resolve exact live [`BodyId`] outputs for a `MaterializeImportedBodies`
    /// step from cached call records.
    pub(crate) fn imported_body_outputs(&self, imported_ids: &[u64]) -> Option<Vec<BodyId>> {
        let outputs = self.outputs?;
        Some(outputs.imported_bodies(imported_ids, self.bodies_by_partition))
    }
}

/// Built-in operation table for the history frame. Later commits and sibling
/// slices extend this slice additively.
pub(crate) const OP_TABLE: &[OpEntry] = &[
    OpEntry {
        op_name: "MaterializeSketchPlane",
        reader: ops::read_sketch_plane,
    },
    OpEntry {
        op_name: "Extrude",
        reader: ops::read_extrude,
    },
    OpEntry {
        op_name: "MaterializeImportedBodies",
        reader: ops::read_imported_bodies,
    },
    OpEntry {
        op_name: "Delete",
        reader: ops::read_delete,
    },
    OpEntry {
        op_name: "Transform",
        reader: ops::read_transform,
    },
];

/// Look up a reader function for `op_name`.
pub(crate) fn lookup_op(op_name: &str) -> Option<OpReader> {
    OP_TABLE
        .iter()
        .find(|entry| entry.op_name == op_name)
        .map(|entry| entry.reader)
}

/// Dispatch one modeling step, falling back to a `Native` feature that retains
/// its operation name and decoded parameters when no reader matches.
pub(crate) fn decode_step(ctx: &mut HistoryContext<'_>, step: &StepNode) -> Feature {
    let outcome = match lookup_op(&step.op_name) {
        Some(reader) => reader(ctx, step),
        None => emit_native_step(ctx, step, "operation has no typed history reader"),
    };
    ctx.losses.extend(outcome.extra_losses);
    let id = outcome
        .feature_id
        .unwrap_or_else(|| step_feature_id(step.id));
    let name = (!step.step_name.trim().is_empty()).then(|| step.step_name.clone());
    Feature {
        id,
        name,
        suppressed: step.suppressed.then_some(Dimension::Literal(true)),
        definition: FeatureDefinition {
            operation: outcome.operation,
            assembly: None,
            refine: None,
            fuzzy_tolerance: None,
        },
        placement: None,
        component: None,
        driven_by: None,
        unstated: None,
        native_ref: Some(step_native_ref(step.id)),
    }
}

/// Build a `FeatureOperation::Native` fallback keeping the step's operation
/// name and decoded parameter values alongside a precise loss note.
pub(crate) fn emit_native_step(
    ctx: &HistoryContext<'_>,
    step: &StepNode,
    reason: &str,
) -> StepOutcome {
    let kind = native_op_kind(&step.op_name);
    let mut native_options = NativeOptions::new();
    collect_native_params(ctx.tree, &step.params, &mut native_options);
    let mut source_settings = NativeOptions::new();
    if let Some(version) = step.version {
        insert_native_option(
            &mut source_settings,
            "step_version",
            NativeOption::Integer(Dimension::Literal(version)),
        );
    }
    if let Some(version) = step.secondary_version {
        insert_native_option(
            &mut source_settings,
            "step_version_secondary",
            NativeOption::Integer(Dimension::Literal(version)),
        );
    }
    let loss = Shapr3dLossCode::HistoryStepNative.note(format!(
        "Shapr3D history step `{}` (op `{}`) retained as native feature: {reason}",
        step.id, step.op_name
    ));
    StepOutcome::new(FeatureOperation::Native {
        kind,
        marker: None,
        native_options,
        source_settings,
    })
    .with_loss(loss)
}

/// Build `shapr3d:<op>` safely even when an operation name is blank or odd.
pub(crate) fn native_op_kind(op_name: &str) -> CodecName {
    let suffix = if op_name.chars().any(|c| !c.is_whitespace()) {
        op_name
    } else {
        "unknown"
    };
    CodecId::new(crate::dialect::registry_ids::FORMAT)
        .and_then(|codec| CodecName::new(&codec, suffix))
        .unwrap_or_else(|| cadmpeg_ir::codec_name!("shapr3d:unknown"))
}

/// Retain decoded parameters of a step into `native_options` under
/// `shapr3d:p0`, `shapr3d:p1`, ...
pub(crate) fn collect_native_params(
    tree: &HistoryTree,
    params: &[i64],
    native_options: &mut NativeOptions,
) {
    for (idx, &param_id) in params.iter().enumerate() {
        let key = format!("p{idx}");
        let value = match tree.node(param_id) {
            Some(HistoryNode::Literal(lit)) => lit.to_native_option(),
            Some(HistoryNode::VarRef { name }) => Some(NativeOption::text(format!("var:{name}"))),
            Some(HistoryNode::Step { op_name, .. }) => {
                Some(NativeOption::text(format!("expr:{op_name}")))
            }
            Some(HistoryNode::List { children }) => Some(NativeOption::List(
                children
                    .iter()
                    .map(|id| NativeOption::Integer(Dimension::Literal(*id)))
                    .collect(),
            )),
            Some(HistoryNode::Damaged { reason }) => {
                Some(NativeOption::text(format!("damaged:{reason}")))
            }
            Some(HistoryNode::ExprWrap { target_node, .. }) => {
                Some(NativeOption::text(format!("expr_wrap:{target_node}")))
            }
            Some(
                HistoryNode::Root { .. } | HistoryNode::Group { .. } | HistoryNode::VarDef { .. },
            )
            | None => None,
        };
        if let Some(value) = value {
            insert_native_option(native_options, &key, value);
        }
    }
}
