// SPDX-License-Identifier: Apache-2.0
//! Variable definitions (`Type 4`) and expression AST lowering (`Type 2/5/6`).

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_core::text::NonBlankString;
use cadmpeg_ir::design::dimension::{Dimension, ParameterRef, RefTarget};
use cadmpeg_ir::design::expr::{AddOp, Expression, MulOp, Neutral, Node, UnaryOp};
use cadmpeg_ir::design::ids::{FeatureId, ParameterId};
use cadmpeg_ir::design::options::NativeOption;
use cadmpeg_ir::design::parameter::{
    DesignParameter, ParameterDefinition, ParameterOwner, ParameterValue,
};
use cadmpeg_ir::design::units::{Quantity, Unit, UnitSymbol, ValueKind};
use cadmpeg_ir::ids::ProductDefinitionId;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::{FiniteReal, Length};

use crate::loss::Shapr3dLossCode;

use super::ids::parameter_id;
use super::tree::{HistoryNode, HistoryTree, VarDefNode};
use super::value::{insert_native_option, int_to_f64, TypedValue, METRES_TO_MM};

// resource-cap: MAX_EXPR_DEPTH = 2
const MAX_EXPR_DEPTH: usize = 64;
// resource-cap: MAX_EXPR_VISITS = 2
const MAX_EXPR_VISITS: usize = 4096;

/// Decoded variable definition table and cached evaluation values.
#[derive(Debug, Default)]
pub(crate) struct VariableScope {
    pub(crate) params_by_name: BTreeMap<String, ParameterId>,
    pub(crate) values_by_name: BTreeMap<String, EvalValue>,
    pub(crate) parameters: Vec<DesignParameter>,
}

/// Evaluated scalar value with source units (metres for length, radians for angle).
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum EvalValue {
    LengthM(f64),
    AngleRad(f64),
    Real(f64),
    Int(i64),
    Bool(bool),
}

impl EvalValue {
    pub(crate) fn as_scalar_f64(self) -> Option<f64> {
        match self {
            Self::LengthM(v) | Self::AngleRad(v) | Self::Real(v) => Some(v),
            Self::Int(i) => int_to_f64(i),
            Self::Bool(_) => None,
        }
    }

    pub(crate) const fn as_length_m(self) -> Option<f64> {
        match self {
            Self::LengthM(v) => Some(v),
            _ => None,
        }
    }
}

/// Lower every root `Type 4` variable definition into a CADIR [`DesignParameter`].
pub(crate) fn build_variable_scope(
    tree: &HistoryTree,
    scope_id: &ProductDefinitionId,
    losses: &mut Vec<LossNote>,
) -> VariableScope {
    let mut out = VariableScope::default();
    for var in &tree.var_defs {
        let (param, eval) = lower_var_def(tree, scope_id, var, losses);
        if let Some(eval) = eval {
            out.values_by_name.insert(var.name.clone(), eval);
        }
        out.params_by_name
            .insert(var.name.clone(), param.id.clone());
        out.parameters.push(param);
    }
    out
}

fn lower_var_def(
    tree: &HistoryTree,
    scope_id: &ProductDefinitionId,
    var: &VarDefNode,
    losses: &mut Vec<LossNote>,
) -> (DesignParameter, Option<EvalValue>) {
    let lit = tree.literal(var.value_node);
    let (kind, unit, definition, value, eval) = match lit {
        Some(TypedValue::Length(m)) => {
            let mm = m * METRES_TO_MM;
            let node = Node::literal(*m, Unit::from(UnitSymbol::M));
            let val = FiniteReal::new(mm).map(ParameterValue::Number);
            (
                Some(ValueKind::Quantity(Quantity::LENGTH)),
                Some(Unit::from(UnitSymbol::M)),
                node.map_or(ParameterDefinition::Unset, |n| {
                    ParameterDefinition::Expression(Expression::Neutral(Neutral(n)))
                }),
                val,
                Some(EvalValue::LengthM(*m)),
            )
        }
        Some(TypedValue::Angle(rad)) => {
            let node = Node::literal(*rad, Unit::from(UnitSymbol::Rad));
            let val = FiniteReal::new(*rad).map(ParameterValue::Number);
            (
                Some(ValueKind::Quantity(Quantity::ANGLE)),
                Some(Unit::from(UnitSymbol::Rad)),
                node.map_or(ParameterDefinition::Unset, |n| {
                    ParameterDefinition::Expression(Expression::Neutral(Neutral(n)))
                }),
                val,
                Some(EvalValue::AngleRad(*rad)),
            )
        }
        Some(TypedValue::Real(r) | TypedValue::RawFloat(r)) => {
            let node = Node::literal(*r, Unit::default());
            let val = FiniteReal::new(*r).map(ParameterValue::Number);
            (
                Some(ValueKind::Quantity(Quantity::REAL)),
                None,
                node.map_or(ParameterDefinition::Unset, |n| {
                    ParameterDefinition::Expression(Expression::Neutral(Neutral(n)))
                }),
                val,
                Some(EvalValue::Real(*r)),
            )
        }
        Some(TypedValue::Int(i)) => (
            Some(ValueKind::Integer),
            None,
            int_to_f64(*i)
                .and_then(|v| Node::literal(v, Unit::default()))
                .map_or(ParameterDefinition::Unset, |n| {
                    ParameterDefinition::Expression(Expression::Neutral(Neutral(n)))
                }),
            Some(ParameterValue::Integer(*i)),
            Some(EvalValue::Int(*i)),
        ),
        Some(TypedValue::Bool(b)) => (
            Some(ValueKind::Boolean),
            None,
            ParameterDefinition::Expression(Expression::Neutral(Neutral(Node::Boolean(*b)))),
            Some(ParameterValue::Boolean(*b)),
            Some(EvalValue::Bool(*b)),
        ),
        _ => {
            losses.push(Shapr3dLossCode::HistoryExpressionPartial.note(format!(
                "variable `{}` (node {}) has unsupported or missing value node {}",
                var.name, var.id, var.value_node
            )));
            (None, None, ParameterDefinition::Unset, None, None)
        }
    };

    let mut native_options = cadmpeg_ir::design::options::NativeOptions::new();
    if var.kind != 1 {
        insert_native_option(
            &mut native_options,
            "variable_kind",
            NativeOption::Integer(Dimension::Literal(var.kind)),
        );
        losses.push(Shapr3dLossCode::HistoryExpressionPartial.note(format!(
            "variable `{}` (node {}) uses kind {}; its meaning is not established",
            var.name, var.id, var.kind
        )));
    }

    let param = DesignParameter {
        id: parameter_id(var.id),
        scope: scope_id.clone(),
        owner: None,
        position: var.position,
        name: NonBlankString::new(&var.name),
        kind,
        unit,
        definition,
        value,
        display: None,
        tolerance: None,
        decimals: None,
        comment: None,
        native_options,
        source_settings: cadmpeg_ir::design::options::NativeOptions::new(),
        native_ref: None,
    };
    (param, eval)
}

/// Inputs required to bind a length-valued parameter node to a CADIR dimension.
pub(crate) struct LengthBind<'a> {
    pub(crate) tree: &'a HistoryTree,
    pub(crate) params_by_name: &'a BTreeMap<String, ParameterId>,
    pub(crate) values_by_name: &'a BTreeMap<String, EvalValue>,
    pub(crate) scope_id: &'a ProductDefinitionId,
    pub(crate) owner: &'a FeatureId,
}

/// Resolve a length-valued parameter node (`Type 3`, `Type 5`, `Type 2` AST,
/// or `Type 6` wrapper) into a CADIR [`Dimension<Length>`] plus an optional
/// cached length in metres and an optional feature-owned parameter.
pub(crate) fn bind_length_param(
    bind: &LengthBind<'_>,
    param_node_id: i64,
    slot_key: &str,
    extra_params: &mut Vec<DesignParameter>,
    losses: &mut Vec<LossNote>,
) -> Option<(Dimension<Length>, Option<f64>)> {
    match bind.tree.node(param_node_id)? {
        HistoryNode::Literal(lit) => {
            let m = lit.as_length_m()?;
            let len = Length::new(m * METRES_TO_MM)?;
            Some((Dimension::Literal(len), Some(m)))
        }
        HistoryNode::VarRef { name } => {
            let param_id = bind.params_by_name.get(name)?.clone();
            let cached_m = bind.values_by_name.get(name).and_then(|v| v.as_length_m());
            Some((Dimension::Parameter(param_id), cached_m))
        }
        HistoryNode::ExprWrap { target_node, .. } => {
            bind_length_param(bind, *target_node, slot_key, extra_params, losses)
        }
        HistoryNode::Step { .. } => {
            let mut visited = BTreeSet::new();
            let mut remaining = MAX_EXPR_VISITS;
            let mut used_unverified_op = false;
            let ast = lower_expr_node(
                bind.tree,
                bind.params_by_name,
                param_node_id,
                0,
                &mut visited,
                &mut remaining,
                &mut used_unverified_op,
            )?;
            let mut eval_state = EvalState {
                tree: bind.tree,
                values_by_name: bind.values_by_name,
                visited: BTreeSet::new(),
                remaining: MAX_EXPR_VISITS,
                memo: BTreeMap::new(),
                transient: false,
            };
            let cached_m =
                eval_expr_node(&mut eval_state, param_node_id, 0).and_then(EvalValue::as_length_m);
            if used_unverified_op {
                losses.push(Shapr3dLossCode::HistoryExpressionPartial.note(format!(
                    "expression node {param_node_id} on {slot_key} uses arithmetic operations whose full edge-case rules are not established"
                )));
            }
            let pid = parameter_id(param_node_id);
            if !extra_params.iter().any(|p| p.id == pid) {
                let value = cached_m
                    .and_then(|m| FiniteReal::new(m * METRES_TO_MM))
                    .map(ParameterValue::Number);
                extra_params.push(DesignParameter {
                    id: pid.clone(),
                    scope: bind.scope_id.clone(),
                    owner: Some(ParameterOwner::Feature(bind.owner.clone())),
                    position: None,
                    name: NonBlankString::new(slot_key),
                    kind: Some(ValueKind::Quantity(Quantity::LENGTH)),
                    unit: Some(Unit::from(UnitSymbol::M)),
                    definition: ParameterDefinition::Expression(Expression::Neutral(Neutral(ast))),
                    value,
                    display: None,
                    tolerance: None,
                    decimals: None,
                    comment: None,
                    native_options: cadmpeg_ir::design::options::NativeOptions::new(),
                    source_settings: cadmpeg_ir::design::options::NativeOptions::new(),
                    native_ref: None,
                });
            }
            Some((Dimension::Parameter(pid), cached_m))
        }
        _ => None,
    }
}

/// Convert an expression AST node into a CADIR neutral [`Node<ParameterRef>`].
pub(crate) fn lower_expr_node(
    tree: &HistoryTree,
    params_by_name: &BTreeMap<String, ParameterId>,
    node_id: i64,
    depth: usize,
    visited: &mut BTreeSet<i64>,
    remaining: &mut usize,
    used_unverified_op: &mut bool,
) -> Option<Node<ParameterRef>> {
    if depth > MAX_EXPR_DEPTH || *remaining == 0 || !visited.insert(node_id) {
        return None;
    }
    *remaining -= 1;
    let result = match tree.node(node_id)? {
        HistoryNode::Literal(lit) => match lit {
            TypedValue::Length(m) => Node::literal(*m, Unit::from(UnitSymbol::M)),
            TypedValue::Angle(rad) => Node::literal(*rad, Unit::from(UnitSymbol::Rad)),
            TypedValue::Real(r) | TypedValue::RawFloat(r) => Node::literal(*r, Unit::default()),
            TypedValue::Int(i) => int_to_f64(*i).and_then(|v| Node::literal(v, Unit::default())),
            TypedValue::Bool(b) => Some(Node::Boolean(*b)),
            _ => None,
        },
        HistoryNode::VarRef { name } => {
            let param_id = params_by_name.get(name)?.clone();
            Some(Node::Reference(ParameterRef {
                target: RefTarget::Parameter(param_id),
                through: None,
            }))
        }
        HistoryNode::ExprWrap { target_node, .. } => lower_expr_node(
            tree,
            params_by_name,
            *target_node,
            depth + 1,
            visited,
            remaining,
            used_unverified_op,
        ),
        HistoryNode::Step {
            op_name, params, ..
        } => match op_name.as_str() {
            "ArithmeticBinaryOperation" => {
                *used_unverified_op = true;
                let op_code = tree.literal(*params.first()?)?.as_int()?;
                let left = lower_expr_node(
                    tree,
                    params_by_name,
                    *params.get(1)?,
                    depth + 1,
                    visited,
                    remaining,
                    used_unverified_op,
                )?;
                let right = lower_expr_node(
                    tree,
                    params_by_name,
                    *params.get(2)?,
                    depth + 1,
                    visited,
                    remaining,
                    used_unverified_op,
                )?;
                match op_code {
                    0 => Some(Node::add(left, AddOp::Add, right)),
                    1 => Some(Node::add(left, AddOp::Subtract, right)),
                    2 => Some(Node::mul(left, MulOp::Multiply, right)),
                    3 => Some(Node::mul(left, MulOp::Divide, right)),
                    _ => None,
                }
            }
            "ArithmeticNegate" => {
                *used_unverified_op = true;
                let operand = lower_expr_node(
                    tree,
                    params_by_name,
                    *params.first()?,
                    depth + 1,
                    visited,
                    remaining,
                    used_unverified_op,
                )?;
                Some(Node::Unary {
                    op: UnaryOp::Negate,
                    operand: Box::new(operand),
                })
            }
            "ApplyUnit" => {
                let unit_code = tree.literal(*params.get(1)?)?.as_int()?;
                let unit = match unit_code {
                    0 => Unit::from(UnitSymbol::Mm),
                    _ => return None,
                };
                let inner = lower_expr_node(
                    tree,
                    params_by_name,
                    *params.first()?,
                    depth + 1,
                    visited,
                    remaining,
                    used_unverified_op,
                )?;
                let unit_one = Node::literal(1.0, unit)?;
                Some(Node::mul(inner, MulOp::Multiply, unit_one))
            }
            _ => None,
        },
        _ => None,
    };
    visited.remove(&node_id);
    result
}

/// Mutable state for bounded, memoized expression evaluation.
pub(crate) struct EvalState<'a> {
    pub(crate) tree: &'a HistoryTree,
    pub(crate) values_by_name: &'a BTreeMap<String, EvalValue>,
    pub(crate) visited: BTreeSet<i64>,
    pub(crate) remaining: usize,
    pub(crate) memo: BTreeMap<i64, Option<EvalValue>>,
    pub(crate) transient: bool,
}

/// Evaluate an expression AST node into source units (metres / radians / real).
pub(crate) fn eval_expr_node(
    state: &mut EvalState<'_>,
    node_id: i64,
    depth: usize,
) -> Option<EvalValue> {
    if depth > MAX_EXPR_DEPTH || state.remaining == 0 {
        state.transient = true;
        return None;
    }
    if let Some(&cached) = state.memo.get(&node_id) {
        return cached;
    }
    if !state.visited.insert(node_id) {
        state.transient = true;
        return None;
    }
    state.remaining -= 1;
    let outer_transient = std::mem::replace(&mut state.transient, false);
    let result = match state.tree.node(node_id) {
        Some(HistoryNode::Literal(lit)) => match lit {
            TypedValue::Length(m) => Some(EvalValue::LengthM(*m)),
            TypedValue::Angle(rad) => Some(EvalValue::AngleRad(*rad)),
            TypedValue::Real(r) | TypedValue::RawFloat(r) => Some(EvalValue::Real(*r)),
            TypedValue::Int(i) => Some(EvalValue::Int(*i)),
            TypedValue::Bool(b) => Some(EvalValue::Bool(*b)),
            _ => None,
        },
        Some(HistoryNode::VarRef { name }) => state.values_by_name.get(name).copied(),
        Some(HistoryNode::ExprWrap { target_node, .. }) => {
            let target = *target_node;
            eval_expr_node(state, target, depth + 1)
        }
        Some(HistoryNode::Step {
            op_name, params, ..
        }) => {
            let op_name = op_name.clone();
            let params = params.clone();
            match op_name.as_str() {
                "ArithmeticBinaryOperation" => (|| {
                    let op_code = state.tree.literal(*params.first()?)?.as_int()?;
                    let lhs = eval_expr_node(state, *params.get(1)?, depth + 1)?;
                    let rhs = eval_expr_node(state, *params.get(2)?, depth + 1)?;
                    eval_binop(op_code, lhs, rhs)
                })(),
                "ArithmeticNegate" => (|| {
                    let inner = eval_expr_node(state, *params.first()?, depth + 1)?;
                    match inner {
                        EvalValue::LengthM(v) => Some(EvalValue::LengthM(-v)),
                        EvalValue::AngleRad(v) => Some(EvalValue::AngleRad(-v)),
                        EvalValue::Real(v) => Some(EvalValue::Real(-v)),
                        EvalValue::Int(v) => v.checked_neg().map(EvalValue::Int),
                        EvalValue::Bool(_) => None,
                    }
                })(),
                "ApplyUnit" => (|| {
                    let unit_code = state.tree.literal(*params.get(1)?)?.as_int()?;
                    let inner = eval_expr_node(state, *params.first()?, depth + 1)?;
                    let scalar = inner.as_scalar_f64()?;
                    match unit_code {
                        0 => {
                            let m = scalar * 0.001;
                            m.is_finite().then_some(EvalValue::LengthM(m))
                        }
                        _ => None,
                    }
                })(),
                _ => None,
            }
        }
        _ => None,
    };
    state.visited.remove(&node_id);
    let sub_transient = state.transient;
    if !sub_transient {
        state.memo.insert(node_id, result);
    }
    state.transient = outer_transient || sub_transient;
    result
}

fn eval_binop(op_code: i64, lhs: EvalValue, rhs: EvalValue) -> Option<EvalValue> {
    let finite = |v: f64| v.is_finite().then_some(v);
    match op_code {
        0 => match (lhs, rhs) {
            (EvalValue::LengthM(l), EvalValue::LengthM(r)) => finite(l + r).map(EvalValue::LengthM),
            (EvalValue::AngleRad(l), EvalValue::AngleRad(r)) => {
                finite(l + r).map(EvalValue::AngleRad)
            }
            (EvalValue::Int(l), EvalValue::Int(r)) => l.checked_add(r).map(EvalValue::Int),
            (EvalValue::Real(_) | EvalValue::Int(_), EvalValue::Real(_) | EvalValue::Int(_)) => {
                finite(lhs.as_scalar_f64()? + rhs.as_scalar_f64()?).map(EvalValue::Real)
            }
            _ => None,
        },
        1 => match (lhs, rhs) {
            (EvalValue::LengthM(l), EvalValue::LengthM(r)) => finite(l - r).map(EvalValue::LengthM),
            (EvalValue::AngleRad(l), EvalValue::AngleRad(r)) => {
                finite(l - r).map(EvalValue::AngleRad)
            }
            (EvalValue::Int(l), EvalValue::Int(r)) => l.checked_sub(r).map(EvalValue::Int),
            (EvalValue::Real(_) | EvalValue::Int(_), EvalValue::Real(_) | EvalValue::Int(_)) => {
                finite(lhs.as_scalar_f64()? - rhs.as_scalar_f64()?).map(EvalValue::Real)
            }
            _ => None,
        },
        2 => match (lhs, rhs) {
            (EvalValue::LengthM(l), EvalValue::Real(_) | EvalValue::Int(_)) => {
                finite(l * rhs.as_scalar_f64()?).map(EvalValue::LengthM)
            }
            (EvalValue::Real(_) | EvalValue::Int(_), EvalValue::LengthM(r)) => {
                finite(lhs.as_scalar_f64()? * r).map(EvalValue::LengthM)
            }
            (EvalValue::AngleRad(l), EvalValue::Real(_) | EvalValue::Int(_)) => {
                finite(l * rhs.as_scalar_f64()?).map(EvalValue::AngleRad)
            }
            (EvalValue::Real(_) | EvalValue::Int(_), EvalValue::AngleRad(r)) => {
                finite(lhs.as_scalar_f64()? * r).map(EvalValue::AngleRad)
            }
            (EvalValue::Int(l), EvalValue::Int(r)) => l.checked_mul(r).map(EvalValue::Int),
            (EvalValue::Real(_) | EvalValue::Int(_), EvalValue::Real(_) | EvalValue::Int(_)) => {
                finite(lhs.as_scalar_f64()? * rhs.as_scalar_f64()?).map(EvalValue::Real)
            }
            _ => None,
        },
        3 => {
            let r = rhs.as_scalar_f64()?;
            if r == 0.0 {
                return None;
            }
            match (lhs, rhs) {
                (EvalValue::LengthM(l), EvalValue::Real(_) | EvalValue::Int(_)) => {
                    finite(l / r).map(EvalValue::LengthM)
                }
                (EvalValue::AngleRad(l), EvalValue::Real(_) | EvalValue::Int(_)) => {
                    finite(l / r).map(EvalValue::AngleRad)
                }
                (EvalValue::LengthM(l), EvalValue::LengthM(_))
                | (EvalValue::AngleRad(l), EvalValue::AngleRad(_)) => {
                    finite(l / r).map(EvalValue::Real)
                }
                (
                    EvalValue::Real(_) | EvalValue::Int(_),
                    EvalValue::Real(_) | EvalValue::Int(_),
                ) => finite(lhs.as_scalar_f64()? / r).map(EvalValue::Real),
                _ => None,
            }
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_tree() -> HistoryTree {
        let mut nodes = BTreeMap::new();
        nodes.insert(
            1,
            HistoryNode::Root {
                children: vec![10, 11],
            },
        );
        nodes.insert(
            10,
            HistoryNode::VarDef {
                name: "w".to_owned(),
                kind: 1,
                value_node: 20,
            },
        );
        nodes.insert(
            11,
            HistoryNode::VarDef {
                name: "t".to_owned(),
                kind: 1,
                value_node: 21,
            },
        );
        nodes.insert(20, HistoryNode::Literal(TypedValue::Length(0.14)));
        nodes.insert(21, HistoryNode::Literal(TypedValue::Length(0.002)));
        nodes.insert(30, HistoryNode::Literal(TypedValue::Int(2))); // *
        nodes.insert(31, HistoryNode::Literal(TypedValue::Real(2.0)));
        nodes.insert(
            32,
            HistoryNode::VarRef {
                name: "t".to_owned(),
            },
        );
        nodes.insert(
            33,
            HistoryNode::Step {
                version: Some(72),
                secondary_version: Some(72),
                step_name: String::new(),
                op_name: "ArithmeticBinaryOperation".to_owned(),
                params: vec![30, 31, 32],
            },
        );
        nodes.insert(40, HistoryNode::Literal(TypedValue::Int(0))); // +
        nodes.insert(
            41,
            HistoryNode::VarRef {
                name: "w".to_owned(),
            },
        );
        nodes.insert(
            42,
            HistoryNode::Step {
                version: Some(72),
                secondary_version: Some(72),
                step_name: String::new(),
                op_name: "ArithmeticBinaryOperation".to_owned(),
                params: vec![40, 41, 33],
            },
        );
        nodes.insert(
            43,
            HistoryNode::Step {
                version: Some(72),
                secondary_version: Some(72),
                step_name: String::new(),
                op_name: "ArithmeticNegate".to_owned(),
                params: vec![42],
            },
        );
        nodes.insert(50, HistoryNode::Literal(TypedValue::Real(5.0)));
        nodes.insert(51, HistoryNode::Literal(TypedValue::Int(0))); // mm
        nodes.insert(
            52,
            HistoryNode::Step {
                version: Some(72),
                secondary_version: Some(72),
                step_name: String::new(),
                op_name: "ApplyUnit".to_owned(),
                params: vec![50, 51],
            },
        );
        nodes.insert(
            60,
            HistoryNode::Step {
                version: Some(72),
                secondary_version: Some(72),
                step_name: String::new(),
                op_name: "ArithmeticNegate".to_owned(),
                params: vec![60],
            },
        );
        nodes.insert(70, HistoryNode::Literal(TypedValue::Int(3))); // /
        nodes.insert(71, HistoryNode::Literal(TypedValue::Real(0.0)));
        nodes.insert(
            72,
            HistoryNode::Step {
                version: Some(72),
                secondary_version: Some(72),
                step_name: String::new(),
                op_name: "ArithmeticBinaryOperation".to_owned(),
                params: vec![70, 50, 71],
            },
        );

        HistoryTree {
            encoding: Some(super::super::tree::HistoryEncoding::MessagePack),
            root_id: Some(1),
            nodes,
            steps: Vec::new(),
            var_defs: vec![
                VarDefNode {
                    id: 10,
                    position: Some(0),
                    name: "w".to_owned(),
                    kind: 1,
                    value_node: 20,
                },
                VarDefNode {
                    id: 11,
                    position: Some(1),
                    name: "t".to_owned(),
                    kind: 1,
                    value_node: 21,
                },
            ],
            suppressed_ids: BTreeSet::new(),
            damaged_nodes: Vec::new(),
            scan_capped: false,
        }
    }

    #[test]
    fn evaluates_and_lowers_arithmetic_negate_and_apply_unit() {
        let tree = sample_tree();
        let scope_id = crate::decode::root_definition_id();
        let mut losses = Vec::new();
        let vars = build_variable_scope(&tree, &scope_id, &mut losses);
        assert_eq!(vars.parameters.len(), 2);
        assert!(losses.is_empty());

        let mut state = EvalState {
            tree: &tree,
            values_by_name: &vars.values_by_name,
            visited: BTreeSet::new(),
            remaining: MAX_EXPR_VISITS,
            memo: BTreeMap::new(),
            transient: false,
        };
        let val = eval_expr_node(&mut state, 42, 0)
            .and_then(EvalValue::as_length_m)
            .unwrap();
        assert!((val - 0.144).abs() < 1e-12);

        state.visited.clear();
        state.remaining = MAX_EXPR_VISITS;
        state.transient = false;
        let neg = eval_expr_node(&mut state, 43, 0)
            .and_then(EvalValue::as_length_m)
            .unwrap();
        assert!((neg + 0.144).abs() < 1e-12);

        state.visited.clear();
        state.remaining = MAX_EXPR_VISITS;
        state.transient = false;
        let mm = eval_expr_node(&mut state, 52, 0)
            .and_then(EvalValue::as_length_m)
            .unwrap();
        assert!((mm - 0.005).abs() < 1e-12);

        let mut used_unverified = false;
        let mut visited = BTreeSet::new();
        let mut rem = MAX_EXPR_VISITS;
        assert!(lower_expr_node(
            &tree,
            &vars.params_by_name,
            43,
            0,
            &mut visited,
            &mut rem,
            &mut used_unverified
        )
        .is_some());
        assert!(used_unverified);

        state.visited.clear();
        state.remaining = MAX_EXPR_VISITS;
        state.transient = false;
        assert!(eval_expr_node(&mut state, 60, 0).is_none());
        state.visited.clear();
        state.remaining = MAX_EXPR_VISITS;
        state.transient = false;
        assert!(eval_expr_node(&mut state, 72, 0).is_none());
    }

    #[test]
    fn dag_expression_respects_visit_budget_and_memoizes_evaluation() {
        let mut nodes = BTreeMap::new();
        nodes.insert(1, HistoryNode::Literal(TypedValue::Int(0)));
        nodes.insert(2, HistoryNode::Literal(TypedValue::Length(0.001)));
        let levels = 60_i64;
        for i in 0..levels {
            let child = if i == 0 { 2 } else { 100 + i - 1 };
            nodes.insert(
                100 + i,
                HistoryNode::Step {
                    version: Some(72),
                    secondary_version: Some(72),
                    step_name: String::new(),
                    op_name: "ArithmeticBinaryOperation".to_owned(),
                    params: vec![1, child, child],
                },
            );
        }
        let tree = HistoryTree {
            encoding: Some(super::super::tree::HistoryEncoding::MessagePack),
            root_id: None,
            nodes,
            steps: Vec::new(),
            var_defs: Vec::new(),
            suppressed_ids: BTreeSet::new(),
            damaged_nodes: Vec::new(),
            scan_capped: false,
        };
        let top = 100 + levels - 1;

        let empty = BTreeMap::new();
        let mut state = EvalState {
            tree: &tree,
            values_by_name: &empty,
            visited: BTreeSet::new(),
            remaining: MAX_EXPR_VISITS,
            memo: BTreeMap::new(),
            transient: false,
        };
        let val = eval_expr_node(&mut state, top, 0)
            .and_then(EvalValue::as_length_m)
            .unwrap();
        let expected = 0.001 * 2_f64.powi(i32::try_from(levels).unwrap());
        assert!((val - expected).abs() / expected < 1e-12);
        assert!(MAX_EXPR_VISITS - state.remaining <= usize::try_from(levels + 2).unwrap());

        let empty_params = BTreeMap::new();
        let mut visited = BTreeSet::new();
        let mut rem = MAX_EXPR_VISITS;
        let mut used_unverified = false;
        assert!(lower_expr_node(
            &tree,
            &empty_params,
            top,
            0,
            &mut visited,
            &mut rem,
            &mut used_unverified
        )
        .is_none());
        assert_eq!(rem, 0);
    }

    #[test]
    fn eval_binop_handles_integers_and_rejects_mismatched_dimensions() {
        assert_eq!(
            eval_binop(2, EvalValue::LengthM(0.01), EvalValue::Int(3)),
            Some(EvalValue::LengthM(0.03))
        );
        assert_eq!(
            eval_binop(2, EvalValue::Int(4), EvalValue::AngleRad(0.5)),
            Some(EvalValue::AngleRad(2.0))
        );
        assert_eq!(
            eval_binop(3, EvalValue::LengthM(0.06), EvalValue::Int(2)),
            Some(EvalValue::LengthM(0.03))
        );
        assert_eq!(
            eval_binop(3, EvalValue::LengthM(0.06), EvalValue::LengthM(0.02)),
            Some(EvalValue::Real(3.0))
        );
        assert_eq!(
            eval_binop(0, EvalValue::Int(7), EvalValue::Int(5)),
            Some(EvalValue::Int(12))
        );
        assert!(eval_binop(2, EvalValue::LengthM(0.02), EvalValue::LengthM(0.03)).is_none());
        assert!(eval_binop(0, EvalValue::LengthM(0.02), EvalValue::Real(1.0)).is_none());
        assert!(eval_binop(0, EvalValue::LengthM(0.02), EvalValue::Int(1)).is_none());
        assert!(eval_binop(3, EvalValue::Real(1.0), EvalValue::LengthM(0.02)).is_none());
        assert!(eval_binop(3, EvalValue::LengthM(0.02), EvalValue::Int(0)).is_none());
    }

    #[test]
    fn bind_length_param_deduplicates_shared_expression_node_id() {
        let tree = sample_tree();
        let scope_id = crate::decode::root_definition_id();
        let mut losses = Vec::new();
        let vars = build_variable_scope(&tree, &scope_id, &mut losses);
        let owner = super::super::ids::step_feature_id(99);
        let bind = LengthBind {
            tree: &tree,
            params_by_name: &vars.params_by_name,
            values_by_name: &vars.values_by_name,
            scope_id: &scope_id,
            owner: &owner,
        };
        let mut extra = Vec::new();
        let first = bind_length_param(&bind, 42, "distance", &mut extra, &mut losses);
        let second = bind_length_param(&bind, 42, "start_offset", &mut extra, &mut losses);
        assert!(first.is_some() && second.is_some());
        assert_eq!(extra.len(), 1);
    }
}
