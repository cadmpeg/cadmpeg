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
use cadmpeg_ir::ids::{BodyId, ProductDefinitionId};
use cadmpeg_ir::report::loss::LossNote;

use crate::loss::Shapr3dLossCode;
use crate::names::HistoryNameTable;

use super::ids::step_feature_id;
use super::ops_bodies;
use super::ops_faces;
use super::refs::TopologyResolver;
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

    #[allow(dead_code)]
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
#[allow(dead_code)]
pub(crate) struct HistoryContext<'a> {
    pub(crate) tree: &'a HistoryTree,
    pub(crate) names: &'a HistoryNameTable,
    pub(crate) refs: &'a TopologyResolver,
    pub(crate) scope_id: ProductDefinitionId,
    pub(crate) params_by_name: BTreeMap<String, ParameterId>,
    pub(crate) step_outputs: BTreeMap<i64, Vec<BodyId>>,
    pub(crate) losses: &'a mut Vec<LossNote>,
}

impl<'a> HistoryContext<'a> {
    pub(crate) fn new(
        tree: &'a HistoryTree,
        names: &'a HistoryNameTable,
        refs: &'a TopologyResolver,
        scope_id: ProductDefinitionId,
        losses: &'a mut Vec<LossNote>,
    ) -> Self {
        Self {
            tree,
            names,
            refs,
            scope_id,
            params_by_name: BTreeMap::new(),
            step_outputs: BTreeMap::new(),
            losses,
        }
    }

    /// Look up a step parameter as a literal [`super::value::TypedValue`].
    #[allow(dead_code)]
    pub(crate) fn param_literal(
        &self,
        step: &StepNode,
        index: usize,
    ) -> Option<&super::value::TypedValue> {
        let &node_id = step.params.get(index)?;
        self.tree.literal(node_id)
    }

    /// Look up the body outputs attributed to a step node, if exact.
    #[allow(dead_code)]
    pub(crate) fn outputs_for_step(&self, node_id: i64) -> Option<&[BodyId]> {
        self.step_outputs.get(&node_id).map(Vec::as_slice)
    }
}

/// Built-in operation table for face, edge, body, boolean, and datum steps.
pub(crate) const OP_TABLE: &[OpEntry] = &[
    OpEntry {
        op_name: "OffsetFace",
        reader: ops_faces::read_offset_face,
    },
    OpEntry {
        op_name: "Fillet",
        reader: ops_faces::read_fillet,
    },
    OpEntry {
        op_name: "Chamfer",
        reader: ops_faces::read_chamfer,
    },
    OpEntry {
        op_name: "Shell",
        reader: ops_faces::read_shell,
    },
    OpEntry {
        op_name: "CreateCGPlaneWithFaceOffset",
        reader: ops_faces::read_cg_plane_face_offset,
    },
    OpEntry {
        op_name: "CreateCGPlaneWithMidPlane",
        reader: ops_faces::read_cg_plane_mid_plane,
    },
    OpEntry {
        op_name: "Align",
        reader: ops_bodies::read_align,
    },
    OpEntry {
        op_name: "Rotate",
        reader: ops_bodies::read_rotate,
    },
    OpEntry {
        op_name: "Loft",
        reader: ops_bodies::read_loft,
    },
    OpEntry {
        op_name: "Boolean",
        reader: ops_bodies::read_boolean,
    },
    OpEntry {
        op_name: "Union",
        reader: ops_bodies::read_union,
    },
    OpEntry {
        op_name: "Subtract",
        reader: ops_bodies::read_subtract,
    },
    OpEntry {
        op_name: "Split",
        reader: ops_bodies::read_split,
    },
    OpEntry {
        op_name: "Revolve",
        reader: ops_bodies::read_revolve,
    },
    OpEntry {
        op_name: "Scale",
        reader: ops_bodies::read_scale,
    },
    OpEntry {
        op_name: "LinearPattern",
        reader: ops_bodies::read_linear_pattern,
    },
    OpEntry {
        op_name: "Sweep",
        reader: ops_bodies::read_sweep,
    },
    OpEntry {
        op_name: "Mirror",
        reader: ops_bodies::read_mirror,
    },
    OpEntry {
        op_name: "ProjectEdge",
        reader: ops_bodies::read_project_edge,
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
        native_ref: None,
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
