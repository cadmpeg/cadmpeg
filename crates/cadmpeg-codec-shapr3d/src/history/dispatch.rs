// SPDX-License-Identifier: Apache-2.0
//! Step operation dispatch table and native fallback builder.
//!
//! Additional operation readers register in [`OP_TABLE`] and return a
//! [`StepOutcome`] without changing the tree or context signatures.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::{Feature, FeatureDefinition, FeatureOperation};
use cadmpeg_ir::design::ids::{FeatureId, ParameterId};
use cadmpeg_ir::design::names::{CodecId, CodecName};
use cadmpeg_ir::design::options::{NativeOption, NativeOptions};
use cadmpeg_ir::design::parameter::DesignParameter;
use cadmpeg_ir::design::selection::{MemberOrder, Selection};
use cadmpeg_ir::ids::{BodyId, ProductDefinitionId};
use cadmpeg_ir::report::loss::LossNote;

use crate::loss::Shapr3dLossCode;
use crate::names::HistoryNameTable;

use super::expr::VariableScope;
use super::ids::step_feature_id;
use super::ops;
use super::ops_bodies;
use super::ops_faces;
use super::outputs::StepOutputs;
use super::refs::{TargetKind, TopologyResolver};
use super::tree::{HistoryNode, HistoryTree, StepNode};
use super::value::insert_native_option;

/// Reader function converting one modeling step into a CADIR operation.
pub(crate) type OpReader = fn(&mut HistoryContext<'_>, &StepNode) -> StepOutcome;

/// Entry mapping a `Shapr3D` history `functionName` / operation name to its
/// reader function.
pub(crate) struct OpEntry {
    pub(crate) op_name: &'static str,
    /// Parameter counts that the reader accepts; empty when it checks each parameter itself.
    pub(crate) arity: &'static [usize],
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

    pub(crate) fn with_losses(mut self, notes: Vec<LossNote>) -> Self {
        self.extra_losses.extend(notes);
        self
    }

    pub(crate) fn with_unresolved(mut self, step: &StepNode, count: usize, what: &str) -> Self {
        self.extra_losses.extend(step.unresolved(count, what));
        self
    }

    /// Charges the assumed parameter layout of `step`.
    pub(crate) fn with_open_layout(self, step: &StepNode) -> Self {
        self.with_loss(step.note(
            Shapr3dLossCode::HistoryOptionPartial,
            "parameter layout and option semantics are not established",
        ))
    }
}

/// Output attribution inputs passed into [`HistoryContext::new`].
pub(crate) struct OutputCtx<'a> {
    pub(crate) outputs: Option<&'a StepOutputs>,
    pub(crate) bodies_by_instance: &'a BTreeMap<(i64, i64), BodyId>,
}

// resource-cap: MAX_NATIVE_PARAM_DEPTH = 2
const MAX_NATIVE_PARAM_DEPTH: usize = 8;
// resource-cap: MAX_NATIVE_PARAM_VISITS = 2
const MAX_NATIVE_PARAM_VISITS: usize = 256;

/// Shared context passed to every step reader.
pub(crate) struct HistoryContext<'a> {
    pub(crate) tree: &'a HistoryTree,
    pub(crate) names: &'a HistoryNameTable,
    pub(crate) refs: &'a TopologyResolver<'a>,
    pub(crate) scope_id: ProductDefinitionId,
    pub(crate) params_by_name: BTreeMap<String, ParameterId>,
    pub(crate) step_outputs: BTreeMap<i64, Vec<BodyId>>,
    pub(crate) losses: &'a mut Vec<LossNote>,
    pub(crate) vars: &'a VariableScope,
    pub(crate) extra_params: Vec<DesignParameter>,
    pub(crate) emitted_expr_params: BTreeSet<ParameterId>,
    pub(crate) outputs: Option<&'a StepOutputs>,
    pub(crate) bodies_by_instance: &'a BTreeMap<(i64, i64), BodyId>,
}

impl<'a> HistoryContext<'a> {
    pub(crate) fn new(
        tree: &'a HistoryTree,
        names: &'a HistoryNameTable,
        refs: &'a TopologyResolver<'a>,
        scope_id: ProductDefinitionId,
        vars: &'a VariableScope,
        output_ctx: &OutputCtx<'a>,
        losses: &'a mut Vec<LossNote>,
    ) -> Self {
        let mut step_outputs = BTreeMap::new();
        if let Some(step_out) = output_ctx.outputs {
            for step in &tree.steps {
                let bodies = step_out.bodies_for_step(step.id, output_ctx.bodies_by_instance);
                if !bodies.is_empty() {
                    step_outputs.insert(step.id, bodies);
                }
            }
        }
        Self {
            tree,
            names,
            refs,
            scope_id,
            params_by_name: vars.params_by_name.clone(),
            step_outputs,
            losses,
            vars,
            extra_params: Vec::new(),
            emitted_expr_params: BTreeSet::new(),
            outputs: output_ctx.outputs,
            bodies_by_instance: output_ctx.bodies_by_instance,
        }
    }

    pub(crate) fn push_extra_params(&mut self, params: Vec<DesignParameter>) {
        for param in params {
            if self.emitted_expr_params.insert(param.id.clone()) {
                self.extra_params.push(param);
            }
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

    /// The `NameID`s of a step parameter that holds a list of them.
    pub(crate) fn names_at(&self, step: &StepNode, index: usize) -> Option<Vec<u64>> {
        self.param_literal(step, index)?.as_name_list()
    }

    /// Selects the entities that `raw_ids` name, with the count of unresolved names.
    pub(crate) fn select<O: MemberOrder>(
        &self,
        raw_ids: &[u64],
        kind: TargetKind,
    ) -> (Selection<O>, usize) {
        self.refs.build_selection(self.names, raw_ids, kind)
    }

    /// Look up the body outputs attributed to a step node, if exact.
    pub(crate) fn outputs_for_step(&self, node_id: i64) -> Option<&[BodyId]> {
        self.step_outputs.get(&node_id).map(Vec::as_slice)
    }

    /// Resolve exact live [`BodyId`] outputs for a `MaterializeImportedBodies`
    /// step from the shared call replay.
    pub(crate) fn imported_body_outputs(&self, imported_ids: &[u64]) -> Option<Vec<BodyId>> {
        let outputs = self.outputs?;
        Some(outputs.imported_bodies(imported_ids, self.bodies_by_instance))
    }

    /// Return the subset of `imported_ids` known to have been deleted or used up.
    pub(crate) fn removed_imported_body_ids(&self, imported_ids: &[u64]) -> Option<Vec<u64>> {
        let outputs = self.outputs?;
        Some(outputs.removed_imported_ids(imported_ids))
    }
}

/// Built-in operation table combining core modeling steps and topology-ref
/// face, edge, body, boolean, pattern, and datum readers.
pub(crate) const OP_TABLE: &[OpEntry] = &[
    OpEntry {
        op_name: "MaterializeSketchPlane",
        arity: &[],
        reader: ops::read_sketch_plane,
    },
    OpEntry {
        op_name: "Extrude",
        arity: &[],
        reader: ops::read_extrude,
    },
    OpEntry {
        op_name: "MaterializeImportedBodies",
        arity: &[],
        reader: ops::read_imported_bodies,
    },
    OpEntry {
        op_name: "Delete",
        arity: &[],
        reader: ops::read_delete,
    },
    OpEntry {
        op_name: "Transform",
        arity: &[],
        reader: ops::read_transform,
    },
    OpEntry {
        op_name: "OffsetFace",
        arity: &[2, 5],
        reader: ops_faces::read_offset_face,
    },
    OpEntry {
        op_name: "Fillet",
        arity: &[8, 9],
        reader: ops_faces::read_fillet,
    },
    OpEntry {
        op_name: "Chamfer",
        arity: &[6, 7],
        reader: ops_faces::read_chamfer,
    },
    OpEntry {
        op_name: "Shell",
        arity: &[2],
        reader: ops_faces::read_shell,
    },
    OpEntry {
        op_name: "CreateCGPlaneWithFaceOffset",
        arity: &[3],
        reader: ops_faces::read_cg_plane_face_offset,
    },
    OpEntry {
        op_name: "CreateCGPlaneWithMidPlane",
        arity: &[3],
        reader: ops_faces::read_cg_plane_mid_plane,
    },
    OpEntry {
        op_name: "Align",
        arity: &[5],
        reader: ops_bodies::read_align,
    },
    OpEntry {
        op_name: "Rotate",
        arity: &[6, 7],
        reader: ops_bodies::read_rotate,
    },
    OpEntry {
        op_name: "Loft",
        arity: &[8],
        reader: ops_bodies::read_loft,
    },
    OpEntry {
        op_name: "Boolean",
        arity: &[7],
        reader: ops_bodies::read_boolean,
    },
    OpEntry {
        op_name: "Union",
        arity: &[8],
        reader: ops_bodies::read_union,
    },
    OpEntry {
        op_name: "Subtract",
        arity: &[6],
        reader: ops_bodies::read_subtract,
    },
    OpEntry {
        op_name: "Split",
        arity: &[3],
        reader: ops_bodies::read_split,
    },
    OpEntry {
        op_name: "Revolve",
        arity: &[4],
        reader: ops_bodies::read_revolve,
    },
    OpEntry {
        op_name: "Scale",
        arity: &[9],
        reader: ops_bodies::read_scale,
    },
    OpEntry {
        op_name: "LinearPattern",
        arity: &[15],
        reader: ops_bodies::read_linear_pattern,
    },
    OpEntry {
        op_name: "Sweep",
        arity: &[2],
        reader: ops_bodies::read_sweep,
    },
    OpEntry {
        op_name: "Mirror",
        arity: &[5],
        reader: ops_bodies::read_mirror,
    },
    OpEntry {
        op_name: "ProjectEdge",
        arity: &[2],
        reader: ops_bodies::read_project_edge,
    },
];

/// Dispatch one modeling step, falling back to a `Native` feature that retains
/// its operation name and decoded parameters when no reader matches.
pub(crate) fn decode_step(ctx: &mut HistoryContext<'_>, step: &StepNode) -> Feature {
    let count = step.params.len();
    let entry = OP_TABLE.iter().find(|entry| entry.op_name == step.op_name);
    let outcome = match entry {
        Some(entry) if !entry.arity.is_empty() && !entry.arity.contains(&count) => {
            let reason = format!("{} has unexpected parameter count {count}", step.op_name);
            emit_native_step(ctx, step, &reason)
        }
        Some(entry) => (entry.reader)(ctx, step),
        None => emit_native_step(ctx, step, "operation has no typed history reader"),
    };
    ctx.losses.extend(outcome.extra_losses);
    let id = outcome
        .feature_id
        .unwrap_or_else(|| step_feature_id(step.id));
    let name = (!step.step_name.trim().is_empty()).then(|| step.step_name.clone());
    Feature {
        name,
        suppressed: step.suppressed.then_some(Dimension::Literal(true)),
        ..Feature::new(id, FeatureDefinition::new(outcome.operation))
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
    let partial = collect_native_params(ctx.tree, &step.params, &mut native_options);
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
    let outcome = StepOutcome::new(FeatureOperation::Native {
        kind,
        marker: None,
        geometry: None,
        native_options,
        source_settings,
    })
    .with_loss(loss);
    if partial.is_empty() {
        return outcome;
    }
    outcome.with_loss(step.note(
        Shapr3dLossCode::HistoryOptionPartial,
        format!("does not state parameter(s) {} in full", partial.join(", ")),
    ))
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
/// `shapr3d:p0`, `shapr3d:p1`, ... Returns the parameters whose values the
/// options leave out in part or in whole.
pub(crate) fn collect_native_params(
    tree: &HistoryTree,
    params: &[i64],
    native_options: &mut NativeOptions,
) -> Vec<String> {
    let mut partial = Vec::new();
    for (idx, &param_id) in params.iter().enumerate() {
        let key = format!("p{idx}");
        let mut remaining = MAX_NATIVE_PARAM_VISITS;
        let mut seen = BTreeSet::new();
        let mut whole = true;
        let value =
            native_option_for_node(tree, param_id, 0, &mut remaining, &mut seen, &mut whole);
        if let Some(value) = value {
            insert_native_option(native_options, &key, value);
        }
        if !whole {
            partial.push(key);
        }
    }
    partial
}

fn native_option_for_node(
    tree: &HistoryTree,
    node_id: i64,
    depth: usize,
    remaining: &mut usize,
    seen: &mut BTreeSet<i64>,
    whole: &mut bool,
) -> Option<NativeOption> {
    if depth > MAX_NATIVE_PARAM_DEPTH || *remaining == 0 || !seen.insert(node_id) {
        *whole = false;
        return None;
    }
    *remaining = remaining.checked_sub(1)?;
    let next_depth = depth.checked_add(1)?;
    let value = match tree.node(node_id) {
        Some(HistoryNode::Literal(lit)) => lit.to_native_option(),
        Some(HistoryNode::VarRef { name }) => Some(NativeOption::text(format!("var:{name}"))),
        Some(HistoryNode::Step { op_name, .. }) => {
            Some(NativeOption::text(format!("expr:{op_name}")))
        }
        Some(HistoryNode::List { children }) => {
            let mut out = Vec::with_capacity(children.len());
            for &child in children {
                if *remaining == 0 {
                    *whole = false;
                    break;
                }
                if let Some(opt) =
                    native_option_for_node(tree, child, next_depth, remaining, seen, whole)
                {
                    out.push(opt);
                }
            }
            Some(NativeOption::List(out))
        }
        Some(HistoryNode::Damaged { reason }) => {
            Some(NativeOption::text(format!("damaged:{reason}")))
        }
        Some(HistoryNode::ExprWrap { target_node, .. }) => {
            native_option_for_node(tree, *target_node, next_depth, remaining, seen, whole)
                .or_else(|| Some(NativeOption::text(format!("expr_wrap:{target_node}"))))
        }
        Some(HistoryNode::Root { .. } | HistoryNode::Group { .. } | HistoryNode::VarDef { .. })
        | None => None,
    };
    let unset = matches!(tree.node(node_id), Some(HistoryNode::Literal(lit)) if lit.is_unset());
    *whole &= unset || value.is_some();
    seen.remove(&node_id);
    value
}
