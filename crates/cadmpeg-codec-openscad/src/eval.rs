// SPDX-License-Identifier: Apache-2.0
//! Bounded pure and procedural expression evaluation and 4x4 affine transform
//! math for `OpenSCAD`.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::BTreeMap;
use std::f64::consts::PI;
use std::fmt::Write;
use std::sync::Arc;

use cadmpeg_ir::topology::Color;

use crate::ast::{BinaryOp, CallArg, Expr, FormalParam, ListCompElem, UnaryOp};
pub(crate) use crate::transform::{Mat2D, Mat4};

/// `OpenSCAD` `version()` tuple reported for pure script evaluation.
const VERSION_TUPLE: [f64; 3] = [2021.0, 1.0, 0.0];

/// `OpenSCAD` `version_num()` integer encoded as `YYYYMMDD`.
const VERSION_NUM: f64 = 20_210_100.0;

/// Absolute tolerance for exact table key matches in `lookup()`.
const LOOKUP_KEY_TOL: f64 = 1e-15;

/// Maximum recursion depth for expression and user-function evaluation.
// resource-cap: MAX_EVAL_DEPTH = 2
pub(crate) const MAX_EVAL_DEPTH: usize = 32;

/// Maximum vector elements produced by a single expression evaluation.
// resource-cap: MAX_EVAL_VECTOR_LEN = 2
pub(crate) const MAX_EVAL_VECTOR_LEN: usize = 100_000;

/// Maximum iteration count for a single `for` loop or range materialization.
// resource-cap: MAX_ITERATIONS = 2
pub(crate) const MAX_ITERATIONS: usize = 10_000;

/// Maximum total expression evaluation steps across a single document.
// resource-cap: MAX_EVAL_STEPS = 2
pub(crate) const MAX_EVAL_STEPS: usize = 200_000;

/// Relative tolerance for floating-point range endpoint comparisons.
const RANGE_REL_TOL: f64 = 1e-9;

/// Shared bounded budget for procedural expression evaluation.
#[derive(Debug, Clone)]
pub(crate) struct EvalBudget {
    steps: usize,
    max_steps: usize,
}

impl EvalBudget {
    pub(crate) const fn new(max_steps: usize) -> Self {
        Self {
            steps: 0,
            max_steps,
        }
    }

    pub(crate) fn charge_step(&mut self) -> Result<(), EvalError> {
        let next = self.steps.checked_add(1).ok_or(EvalError::CapExceeded)?;
        if next > self.max_steps {
            return Err(EvalError::CapExceeded);
        }
        self.steps = next;
        Ok(())
    }
}

impl Default for EvalBudget {
    fn default() -> Self {
        Self::new(MAX_EVAL_STEPS)
    }
}

/// Evaluation failure classification.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum EvalError {
    CapExceeded,
    Unsupported,
    Failed,
}

/// User-defined pure `OpenSCAD` `function` declaration.
#[derive(Debug, Clone)]
pub(crate) struct FunctionDef {
    pub(crate) params: Vec<FormalParam>,
    pub(crate) body: Expr,
}

/// First-class anonymous `OpenSCAD` function closure capturing its lexical scope.
#[derive(Debug)]
struct ClosureDef {
    params: Vec<FormalParam>,
    body: Expr,
    env: EvalEnv,
}

/// Shareable handle to a captured anonymous function closure.
#[derive(Debug, Clone)]
pub(crate) struct ClosureValue(Arc<ClosureDef>);

impl PartialEq for ClosureValue {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}

/// Evaluated `OpenSCAD` value.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Value {
    Number(f64),
    Bool(bool),
    String(String),
    Undef,
    Vector(Vec<Self>),
    Range { start: f64, step: f64, end: f64 },
    Function(ClosureValue),
}

impl Value {
    pub(crate) fn as_f64(&self) -> Option<f64> {
        match self {
            Self::Number(v) if v.is_finite() => Some(*v),
            _ => None,
        }
    }

    pub(crate) const fn as_bool(&self) -> Option<bool> {
        match self {
            Self::Bool(b) => Some(*b),
            _ => None,
        }
    }

    pub(crate) fn as_str(&self) -> Option<&str> {
        match self {
            Self::String(s) => Some(s.as_str()),
            _ => None,
        }
    }

    pub(crate) fn as_vec(&self) -> Option<&[Self]> {
        match self {
            Self::Vector(items) => Some(items.as_slice()),
            _ => None,
        }
    }

    pub(crate) fn as_vec2(&self) -> Option<[f64; 2]> {
        let items = self.as_vec()?;
        match items {
            [x, y] => Some([x.as_f64()?, y.as_f64()?]),
            _ => None,
        }
    }

    pub(crate) fn as_vec2_uniform(&self) -> Option<[f64; 2]> {
        if let Some(s) = self.as_f64() {
            return Some([s, s]);
        }
        let items = self.as_vec()?;
        match items {
            [x, y] => Some([x.as_f64()?, y.as_f64()?]),
            [x] => Some([x.as_f64()?, 1.0]),
            _ => None,
        }
    }

    pub(crate) fn as_vec3(&self) -> Option<[f64; 3]> {
        let items = self.as_vec()?;
        match items {
            [x, y, z] => Some([x.as_f64()?, y.as_f64()?, z.as_f64()?]),
            [x, y] => Some([x.as_f64()?, y.as_f64()?, 0.0]),
            [x] => Some([x.as_f64()?, 0.0, 0.0]),
            _ => None,
        }
    }

    pub(crate) fn as_vec3_uniform(&self) -> Option<[f64; 3]> {
        if let Some(s) = self.as_f64() {
            return Some([s, s, s]);
        }
        let items = self.as_vec()?;
        match items {
            [x, y, z] => Some([x.as_f64()?, y.as_f64()?, z.as_f64()?]),
            [x, y] => Some([x.as_f64()?, y.as_f64()?, 1.0]),
            [x] => Some([x.as_f64()?, 1.0, 1.0]),
            _ => None,
        }
    }

    pub(crate) fn truthy(&self) -> bool {
        match self {
            Self::Bool(b) => *b,
            Self::Number(n) => *n != 0.0 && !n.is_nan(),
            Self::String(s) => !s.is_empty(),
            Self::Vector(v) => !v.is_empty(),
            Self::Range { .. } => true,
            Self::Function(_) => true,
            Self::Undef => false,
        }
    }

    /// Expands a vector or range value into a bounded slice of elements.
    pub(crate) fn to_iter_values(&self, budget: &mut EvalBudget) -> Result<Vec<Self>, EvalError> {
        match self {
            Self::Vector(items) => {
                if items.len() > MAX_ITERATIONS {
                    return Err(EvalError::CapExceeded);
                }
                Ok(items.clone())
            }
            Self::Range { start, step, end } => expand_range(*start, *step, *end, budget),
            _ => Err(EvalError::Unsupported),
        }
    }
}

fn expand_range(
    start: f64,
    step: f64,
    end: f64,
    budget: &mut EvalBudget,
) -> Result<Vec<Value>, EvalError> {
    if !start.is_finite() || !step.is_finite() || !end.is_finite() || step == 0.0 {
        return Err(EvalError::Failed);
    }
    let tol = step.abs() * RANGE_REL_TOL;
    let mut out = Vec::new();
    let mut k = 0usize;
    loop {
        let k_f = f64::from(u32::try_from(k).map_err(|_| EvalError::CapExceeded)?);
        let val = start + step * k_f;
        if !val.is_finite() {
            return Err(EvalError::Failed);
        }
        let within = if step > 0.0 {
            val <= end + tol
        } else {
            val >= end - tol
        };
        if !within {
            break;
        }
        if out.len() >= MAX_ITERATIONS {
            return Err(EvalError::CapExceeded);
        }
        budget.charge_step()?;
        out.push(Value::Number(val));
        k = k.checked_add(1).ok_or(EvalError::CapExceeded)?;
    }
    Ok(out)
}

/// Lexical and dynamic (`$`-prefixed) binding environment.
#[derive(Debug, Default, Clone)]
pub(crate) struct EvalEnv {
    globals: BTreeMap<String, Value>,
    locals: BTreeMap<String, Value>,
    dynamic: BTreeMap<String, Value>,
    functions: BTreeMap<String, FunctionDef>,
}

impl EvalEnv {
    pub(crate) fn new() -> Self {
        let mut globals = BTreeMap::new();
        globals.insert("PI".to_owned(), Value::Number(PI));
        Self {
            globals,
            locals: BTreeMap::new(),
            dynamic: BTreeMap::new(),
            functions: BTreeMap::new(),
        }
    }

    pub(crate) fn insert_global(&mut self, name: String, value: Value) {
        if name.starts_with('$') {
            self.dynamic.insert(name, value);
        } else {
            self.globals.insert(name, value);
        }
    }

    pub(crate) fn insert_scoped(&mut self, name: String, value: Value) {
        if name.starts_with('$') {
            self.dynamic.insert(name, value);
        } else {
            self.locals.insert(name, value);
        }
    }

    pub(crate) fn register_function(&mut self, name: String, def: FunctionDef) {
        self.functions.insert(name, def);
    }

    #[cfg(test)]
    pub(crate) fn insert(&mut self, name: String, value: Value) {
        self.insert_global(name, value);
    }

    pub(crate) fn get(&self, name: &str) -> Option<&Value> {
        if name.starts_with('$') {
            self.dynamic.get(name)
        } else {
            self.locals.get(name).or_else(|| self.globals.get(name))
        }
    }

    /// Creates a fresh lexical child scope for a top-level user module or
    /// function call while inheriting dynamic (`$`-prefixed) variables.
    pub(crate) fn child_call_env(&self) -> Self {
        Self {
            globals: self.globals.clone(),
            locals: BTreeMap::new(),
            dynamic: self.dynamic.clone(),
            functions: self.functions.clone(),
        }
    }

    /// Clones this environment with an overlaid dynamic (`$`-prefixed) scope,
    /// used when evaluating forwarded `children()` inside a user module.
    pub(crate) fn with_dynamic_from(&self, caller: &Self) -> Self {
        Self {
            globals: self.globals.clone(),
            locals: self.locals.clone(),
            dynamic: caller.dynamic.clone(),
            functions: self.functions.clone(),
        }
    }

    pub(crate) fn eval(&self, expr: &Expr) -> Option<Value> {
        let mut budget = EvalBudget::default();
        self.eval_checked(expr, &mut budget).ok()
    }

    pub(crate) fn eval_checked(
        &self,
        expr: &Expr,
        budget: &mut EvalBudget,
    ) -> Result<Value, EvalError> {
        self.eval_depth(expr, 0, budget)
    }

    /// Binds positional, named, and default arguments for a user-defined
    /// function or module call. Returns the callee environment and any extra
    /// `$`-variable overrides passed as named arguments.
    pub(crate) fn bind_call_params(
        &self,
        params: &[FormalParam],
        args: &[CallArg],
        depth: usize,
        budget: &mut EvalBudget,
    ) -> Result<Self, EvalError> {
        let mut callee = self.child_call_env();
        let mut assigned: BTreeMap<String, Value> = BTreeMap::new();

        // First bind positional arguments in declaration order.
        let mut pos_idx = 0usize;
        for arg in args {
            if let Some(name) = &arg.name {
                let val = self.eval_depth(&arg.value, depth, budget)?;
                if name.starts_with('$') {
                    callee.dynamic.insert(name.clone(), val);
                } else {
                    assigned.insert(name.clone(), val);
                }
            } else if let Some(param) = params.get(pos_idx) {
                let val = self.eval_depth(&arg.value, depth, budget)?;
                assigned.insert(param.name.clone(), val);
                pos_idx = pos_idx.checked_add(1).ok_or(EvalError::CapExceeded)?;
            } else {
                // Extra positional argument evaluated for errors/budget and ignored.
                self.eval_depth(&arg.value, depth, budget)?;
            }
        }

        // Fill parameters sequentially so later defaults can reference earlier params.
        for param in params {
            let value = if let Some(val) = assigned.remove(&param.name) {
                val
            } else if let Some(default_expr) = &param.default {
                callee.eval_depth(default_expr, depth, budget)?
            } else {
                Value::Undef
            };
            callee.insert_scoped(param.name.clone(), value);
        }

        Ok(callee)
    }

    fn eval_depth(
        &self,
        expr: &Expr,
        depth: usize,
        budget: &mut EvalBudget,
    ) -> Result<Value, EvalError> {
        if depth >= MAX_EVAL_DEPTH {
            return Err(EvalError::CapExceeded);
        }
        budget.charge_step()?;
        let next = depth.checked_add(1).ok_or(EvalError::CapExceeded)?;
        match expr {
            Expr::Number(n) => n
                .is_finite()
                .then_some(Value::Number(*n))
                .ok_or(EvalError::Failed),
            Expr::Bool(b) => Ok(Value::Bool(*b)),
            Expr::String(s) => Ok(Value::String(s.clone())),
            Expr::Undef => Ok(Value::Undef),
            Expr::Ident(name) => self.get(name).cloned().ok_or(EvalError::Failed),
            Expr::Vector(items) => {
                if items.len() > MAX_EVAL_VECTOR_LEN {
                    return Err(EvalError::CapExceeded);
                }
                let mut out = Vec::with_capacity(items.len());
                for item in items {
                    out.push(self.eval_depth(item, next, budget)?);
                }
                Ok(Value::Vector(out))
            }
            Expr::Range { start, step, end } => {
                let s = self
                    .eval_depth(start, next, budget)?
                    .as_f64()
                    .ok_or(EvalError::Failed)?;
                let st = match step {
                    Some(st_expr) => self
                        .eval_depth(st_expr, next, budget)?
                        .as_f64()
                        .ok_or(EvalError::Failed)?,
                    None => 1.0,
                };
                let e = self
                    .eval_depth(end, next, budget)?
                    .as_f64()
                    .ok_or(EvalError::Failed)?;
                if st == 0.0 {
                    return Err(EvalError::Failed);
                }
                Ok(Value::Range {
                    start: s,
                    step: st,
                    end: e,
                })
            }
            Expr::Let { bindings, body } => {
                let mut scoped = self.clone();
                for binding in bindings {
                    let Some(name) = &binding.name else {
                        return Err(EvalError::Failed);
                    };
                    let val = scoped.eval_depth(&binding.value, next, budget)?;
                    scoped.insert_scoped(name.clone(), val);
                }
                scoped.eval_depth(body, next, budget)
            }
            Expr::ListComp(elems) => {
                let mut out = Vec::new();
                for elem in elems {
                    self.eval_list_comp_elem(elem, &mut out, next, budget)?;
                }
                Ok(Value::Vector(out))
            }
            Expr::Unsupported(_) => Err(EvalError::Unsupported),
            Expr::Unary { op, operand } => {
                let val = self.eval_depth(operand, next, budget)?;
                match op {
                    UnaryOp::Plus => Ok(Value::Number(val.as_f64().ok_or(EvalError::Failed)?)),
                    UnaryOp::Neg => match val {
                        Value::Number(v) => {
                            let neg = -v;
                            neg.is_finite()
                                .then_some(Value::Number(neg))
                                .ok_or(EvalError::Failed)
                        }
                        Value::Vector(items) => {
                            let mut out = Vec::with_capacity(items.len());
                            for item in items {
                                let n = -item.as_f64().ok_or(EvalError::Failed)?;
                                if !n.is_finite() {
                                    return Err(EvalError::Failed);
                                }
                                out.push(Value::Number(n));
                            }
                            Ok(Value::Vector(out))
                        }
                        _ => Err(EvalError::Failed),
                    },
                    UnaryOp::Not => Ok(Value::Bool(!val.truthy())),
                }
            }
            Expr::Binary { op, left, right } => {
                if matches!(op, BinaryOp::And) {
                    let lhs = self.eval_depth(left, next, budget)?;
                    if !lhs.truthy() {
                        return Ok(Value::Bool(false));
                    }
                    let rhs = self.eval_depth(right, next, budget)?;
                    return Ok(Value::Bool(rhs.truthy()));
                }
                if matches!(op, BinaryOp::Or) {
                    let lhs = self.eval_depth(left, next, budget)?;
                    if lhs.truthy() {
                        return Ok(Value::Bool(true));
                    }
                    let rhs = self.eval_depth(right, next, budget)?;
                    return Ok(Value::Bool(rhs.truthy()));
                }
                let lhs = self.eval_depth(left, next, budget)?;
                let rhs = self.eval_depth(right, next, budget)?;
                eval_binary(*op, &lhs, &rhs).ok_or(EvalError::Failed)
            }
            Expr::Ternary {
                cond,
                then_expr,
                else_expr,
            } => {
                let cond_val = self.eval_depth(cond, next, budget)?;
                if cond_val.truthy() {
                    self.eval_depth(then_expr, next, budget)
                } else {
                    self.eval_depth(else_expr, next, budget)
                }
            }
            Expr::Index { target, index } => {
                let container = self.eval_depth(target, next, budget)?;
                let idx_f = self
                    .eval_depth(index, next, budget)?
                    .as_f64()
                    .ok_or(EvalError::Failed)?;
                if idx_f < 0.0 || idx_f.fract() != 0.0 {
                    return Err(EvalError::Failed);
                }
                let idx = usize_from_nonneg_exact_f64(idx_f).ok_or(EvalError::Failed)?;
                match container {
                    Value::Vector(items) => items.get(idx).cloned().ok_or(EvalError::Failed),
                    Value::Range { start, step, end } => {
                        let k_f = f64::from(u32::try_from(idx).map_err(|_| EvalError::Failed)?);
                        let val = start + step * k_f;
                        let tol = step.abs() * RANGE_REL_TOL;
                        let within = if step > 0.0 {
                            val <= end + tol
                        } else {
                            val >= end - tol
                        };
                        if val.is_finite() && within {
                            Ok(Value::Number(val))
                        } else {
                            Err(EvalError::Failed)
                        }
                    }
                    Value::String(s) => s
                        .chars()
                        .nth(idx)
                        .map(|ch| Value::String(ch.to_string()))
                        .ok_or(EvalError::Failed),
                    _ => Err(EvalError::Failed),
                }
            }
            Expr::Member { target, field } => {
                let container = self.eval_depth(target, next, budget)?;
                let items = container.as_vec().ok_or(EvalError::Failed)?;
                let idx = match field.as_str() {
                    "x" => 0,
                    "y" => 1,
                    "z" => 2,
                    _ => return Err(EvalError::Failed),
                };
                items.get(idx).cloned().ok_or(EvalError::Failed)
            }
            Expr::Call { name, args } => self.eval_call(name, args, next, budget),
            Expr::CallValue { callee, args } => {
                let target = self.eval_depth(callee, next, budget)?;
                let Value::Function(closure) = target else {
                    return Err(EvalError::Failed);
                };
                self.invoke_closure(&closure, args, next, budget)
            }
            Expr::FunctionLiteral { params, body } => {
                Ok(Value::Function(ClosureValue(Arc::new(ClosureDef {
                    params: params.clone(),
                    body: (**body).clone(),
                    env: self.clone(),
                }))))
            }
        }
    }

    fn eval_list_comp_elem(
        &self,
        elem: &ListCompElem,
        out: &mut Vec<Value>,
        depth: usize,
        budget: &mut EvalBudget,
    ) -> Result<(), EvalError> {
        if depth >= MAX_EVAL_DEPTH {
            return Err(EvalError::CapExceeded);
        }
        budget.charge_step()?;
        let next = depth.checked_add(1).ok_or(EvalError::CapExceeded)?;
        match elem {
            ListCompElem::Value(expr) => {
                if out.len() >= MAX_EVAL_VECTOR_LEN {
                    return Err(EvalError::CapExceeded);
                }
                let val = self.eval_depth(expr, next, budget)?;
                out.push(val);
                Ok(())
            }
            ListCompElem::Each(expr) => {
                let val = self.eval_depth(expr, next, budget)?;
                match val {
                    Value::Vector(items) => {
                        let new_len = out
                            .len()
                            .checked_add(items.len())
                            .ok_or(EvalError::CapExceeded)?;
                        if new_len > MAX_EVAL_VECTOR_LEN {
                            return Err(EvalError::CapExceeded);
                        }
                        out.extend(items);
                        Ok(())
                    }
                    Value::Range { start, step, end } => {
                        let items = expand_range(start, step, end, budget)?;
                        let new_len = out
                            .len()
                            .checked_add(items.len())
                            .ok_or(EvalError::CapExceeded)?;
                        if new_len > MAX_EVAL_VECTOR_LEN {
                            return Err(EvalError::CapExceeded);
                        }
                        out.extend(items);
                        Ok(())
                    }
                    other => {
                        if out.len() >= MAX_EVAL_VECTOR_LEN {
                            return Err(EvalError::CapExceeded);
                        }
                        out.push(other);
                        Ok(())
                    }
                }
            }
            ListCompElem::Let { bindings, body } => {
                let mut scoped = self.clone();
                for binding in bindings {
                    let Some(name) = &binding.name else {
                        return Err(EvalError::Failed);
                    };
                    let val = scoped.eval_depth(&binding.value, next, budget)?;
                    scoped.insert_scoped(name.clone(), val);
                }
                scoped.eval_list_comp_elem(body, out, next, budget)
            }
            ListCompElem::If {
                cond,
                then_elem,
                else_elem,
            } => {
                let cond_val = self.eval_depth(cond, next, budget)?;
                if cond_val.truthy() {
                    self.eval_list_comp_elem(then_elem, out, next, budget)
                } else if let Some(else_branch) = else_elem {
                    self.eval_list_comp_elem(else_branch, out, next, budget)
                } else {
                    Ok(())
                }
            }
            ListCompElem::For { bindings, body } => {
                self.eval_list_comp_for(bindings, body, out, next, budget)
            }
        }
    }

    fn eval_list_comp_for(
        &self,
        bindings: &[CallArg],
        body: &ListCompElem,
        out: &mut Vec<Value>,
        depth: usize,
        budget: &mut EvalBudget,
    ) -> Result<(), EvalError> {
        let Some((first, rest)) = bindings.split_first() else {
            return self.eval_list_comp_elem(body, out, depth, budget);
        };
        let Some(name) = &first.name else {
            return Err(EvalError::Failed);
        };
        let iterable = self.eval_depth(&first.value, depth, budget)?;
        let items = iterable.to_iter_values(budget)?;
        let next = depth.checked_add(1).ok_or(EvalError::CapExceeded)?;
        for item in items {
            let mut scoped = self.clone();
            scoped.insert_scoped(name.clone(), item);
            scoped.eval_list_comp_for(rest, body, out, next, budget)?;
        }
        Ok(())
    }

    fn invoke_closure(
        &self,
        closure: &ClosureValue,
        args: &[CallArg],
        depth: usize,
        budget: &mut EvalBudget,
    ) -> Result<Value, EvalError> {
        // Evaluate argument expressions in the caller's environment, then bind
        // into the closure's captured lexical environment with caller's `$`-vars.
        let mut callee = closure.0.env.with_dynamic_from(self);
        let mut assigned: BTreeMap<String, Value> = BTreeMap::new();
        let mut pos_idx = 0usize;
        for arg in args {
            if let Some(name) = &arg.name {
                let val = self.eval_depth(&arg.value, depth, budget)?;
                if name.starts_with('$') {
                    callee.dynamic.insert(name.clone(), val);
                } else {
                    assigned.insert(name.clone(), val);
                }
            } else if let Some(param) = closure.0.params.get(pos_idx) {
                let val = self.eval_depth(&arg.value, depth, budget)?;
                assigned.insert(param.name.clone(), val);
                pos_idx = pos_idx.checked_add(1).ok_or(EvalError::CapExceeded)?;
            } else {
                self.eval_depth(&arg.value, depth, budget)?;
            }
        }
        for param in &closure.0.params {
            let value = if let Some(val) = assigned.remove(&param.name) {
                val
            } else if let Some(default_expr) = &param.default {
                callee.eval_depth(default_expr, depth, budget)?
            } else {
                Value::Undef
            };
            callee.insert_scoped(param.name.clone(), value);
        }
        callee.eval_depth(&closure.0.body, depth, budget)
    }

    fn eval_call(
        &self,
        name: &str,
        args: &[CallArg],
        depth: usize,
        budget: &mut EvalBudget,
    ) -> Result<Value, EvalError> {
        // Bound closure value in lexical/global scope takes precedence over
        // named declarations when shadowed by a local parameter or `let`.
        if let Some(Value::Function(closure)) = self.locals.get(name) {
            return self.invoke_closure(closure, args, depth, budget);
        }
        // User-defined function declaration takes precedence over builtins.
        if let Some(def) = self.functions.get(name).cloned() {
            let callee = self.bind_call_params(&def.params, args, depth, budget)?;
            return callee.eval_depth(&def.body, depth, budget);
        }
        // Global variable holding a closure value.
        if let Some(Value::Function(closure)) = self.globals.get(name) {
            return self.invoke_closure(closure, args, depth, budget);
        }
        self.eval_builtin_call(name, args, depth, budget)
    }

    fn eval_builtin_call(
        &self,
        name: &str,
        args: &[CallArg],
        depth: usize,
        budget: &mut EvalBudget,
    ) -> Result<Value, EvalError> {
        if args.iter().any(|arg| arg.name.is_some()) {
            return Err(EvalError::Unsupported);
        }
        let mut vals = Vec::with_capacity(args.len());
        for arg in args {
            vals.push(self.eval_depth(&arg.value, depth, budget)?);
        }
        eval_builtin_values(name, vals)
    }
}

fn eval_binary(op: BinaryOp, lhs: &Value, rhs: &Value) -> Option<Value> {
    match op {
        BinaryOp::And => return Some(Value::Bool(lhs.truthy() && rhs.truthy())),
        BinaryOp::Or => return Some(Value::Bool(lhs.truthy() || rhs.truthy())),
        BinaryOp::Eq => return Some(Value::Bool(lhs == rhs)),
        BinaryOp::Ne => return Some(Value::Bool(lhs != rhs)),
        _ => {}
    }
    if let (Some(a), Some(b)) = (lhs.as_f64(), rhs.as_f64()) {
        return match op {
            BinaryOp::Add => finite_num(a + b),
            BinaryOp::Sub => finite_num(a - b),
            BinaryOp::Mul => finite_num(a * b),
            BinaryOp::Div => finite_num(a / b),
            BinaryOp::Rem => finite_num(a % b),
            BinaryOp::Pow => finite_num(a.powf(b)),
            BinaryOp::Lt => Some(Value::Bool(a < b)),
            BinaryOp::Le => Some(Value::Bool(a <= b)),
            BinaryOp::Gt => Some(Value::Bool(a > b)),
            BinaryOp::Ge => Some(Value::Bool(a >= b)),
            BinaryOp::Eq | BinaryOp::Ne | BinaryOp::And | BinaryOp::Or => None,
        };
    }
    // Vector +/- vector, dot product, and scalar * vector / vector * scalar / vector / scalar.
    match (op, lhs, rhs) {
        (BinaryOp::Add | BinaryOp::Sub, Value::Vector(a), Value::Vector(b))
            if a.len() == b.len() && a.len() <= MAX_EVAL_VECTOR_LEN =>
        {
            let mut out = Vec::with_capacity(a.len());
            for (x, y) in a.iter().zip(b.iter()) {
                let xv = x.as_f64()?;
                let yv = y.as_f64()?;
                let res = if matches!(op, BinaryOp::Add) {
                    xv + yv
                } else {
                    xv - yv
                };
                if !res.is_finite() {
                    return None;
                }
                out.push(Value::Number(res));
            }
            Some(Value::Vector(out))
        }
        (BinaryOp::Mul, Value::Vector(a), Value::Vector(b))
            if a.len() == b.len() && a.len() <= MAX_EVAL_VECTOR_LEN =>
        {
            let mut sum = 0.0_f64;
            for (x, y) in a.iter().zip(b.iter()) {
                sum += x.as_f64()? * y.as_f64()?;
            }
            finite_num(sum)
        }
        (BinaryOp::Mul, Value::Vector(vec), Value::Number(s))
        | (BinaryOp::Mul, Value::Number(s), Value::Vector(vec))
            if s.is_finite() && vec.len() <= MAX_EVAL_VECTOR_LEN =>
        {
            let mut out = Vec::with_capacity(vec.len());
            for item in vec {
                let res = item.as_f64()? * s;
                if !res.is_finite() {
                    return None;
                }
                out.push(Value::Number(res));
            }
            Some(Value::Vector(out))
        }
        (BinaryOp::Div, Value::Vector(vec), Value::Number(s))
            if s.is_finite() && vec.len() <= MAX_EVAL_VECTOR_LEN =>
        {
            let mut out = Vec::with_capacity(vec.len());
            for item in vec {
                let res = item.as_f64()? / s;
                if !res.is_finite() {
                    return None;
                }
                out.push(Value::Number(res));
            }
            Some(Value::Vector(out))
        }
        _ => None,
    }
}

fn range_len(start: f64, step: f64, end: f64) -> Option<usize> {
    if !start.is_finite() || !step.is_finite() || !end.is_finite() || step == 0.0 {
        return None;
    }
    if (step > 0.0 && end < start - step.abs() * RANGE_REL_TOL)
        || (step < 0.0 && end > start + step.abs() * RANGE_REL_TOL)
    {
        return Some(0);
    }
    let span = (end - start) / step;
    if !span.is_finite() || span < -RANGE_REL_TOL {
        return Some(0);
    }
    let count_f = (span + RANGE_REL_TOL).floor() + 1.0;
    if !count_f.is_finite() || count_f < 0.0 {
        return None;
    }
    usize_from_nonneg_exact_f64(count_f)
}

fn usize_from_nonneg_exact_f64(value: f64) -> Option<usize> {
    if !value.is_finite() || value < 0.0 || value > f64::from(u32::MAX) || value.fract() != 0.0 {
        return None;
    }
    let formatted = format!("{value:.0}");
    formatted.parse::<usize>().ok()
}

fn finite_num(v: f64) -> Option<Value> {
    v.is_finite().then_some(Value::Number(v))
}

fn eval_builtin_values(name: &str, vals: Vec<Value>) -> Result<Value, EvalError> {
    match name {
        "is_undef" => {
            let [v] = vals.as_slice() else {
                return Err(EvalError::Failed);
            };
            return Ok(Value::Bool(matches!(v, Value::Undef)));
        }
        "is_bool" => {
            let [v] = vals.as_slice() else {
                return Err(EvalError::Failed);
            };
            return Ok(Value::Bool(matches!(v, Value::Bool(_))));
        }
        "is_num" => {
            let [v] = vals.as_slice() else {
                return Err(EvalError::Failed);
            };
            return Ok(Value::Bool(matches!(v, Value::Number(n) if n.is_finite())));
        }
        "is_string" => {
            let [v] = vals.as_slice() else {
                return Err(EvalError::Failed);
            };
            return Ok(Value::Bool(matches!(v, Value::String(_))));
        }
        "is_list" => {
            let [v] = vals.as_slice() else {
                return Err(EvalError::Failed);
            };
            return Ok(Value::Bool(matches!(v, Value::Vector(_))));
        }
        "is_function" => {
            let [v] = vals.as_slice() else {
                return Err(EvalError::Failed);
            };
            return Ok(Value::Bool(matches!(v, Value::Function(_))));
        }
        "version" if vals.is_empty() => {
            return Ok(Value::Vector(
                VERSION_TUPLE.into_iter().map(Value::Number).collect(),
            ));
        }
        "version_num" if vals.is_empty() => {
            return Ok(Value::Number(VERSION_NUM));
        }
        "str" => {
            let mut out = String::new();
            for val in &vals {
                format_value_into(val, &mut out)?;
            }
            return Ok(Value::String(out));
        }
        "chr" => return eval_chr(&vals),
        "ord" => {
            let [v] = vals.as_slice() else {
                return Err(EvalError::Failed);
            };
            let s = v.as_str().ok_or(EvalError::Failed)?;
            return Ok(s
                .chars()
                .next()
                .map_or(Value::Undef, |ch| Value::Number(f64::from(u32::from(ch)))));
        }
        "lookup" => return eval_lookup(&vals),
        "search" => return eval_search(&vals),
        "concat" => return eval_concat(vals),
        "cross" => return eval_cross(&vals),
        _ => {}
    }

    let result = match (name, vals.as_slice()) {
        ("abs", [v]) => v.as_f64().ok_or(EvalError::Failed)?.abs(),
        ("sign", [v]) => {
            let x = v.as_f64().ok_or(EvalError::Failed)?;
            if x > 0.0 {
                1.0
            } else if x < 0.0 {
                -1.0
            } else {
                0.0
            }
        }
        // OpenSCAD trigonometric functions take and return degrees.
        ("sin", [v]) => v.as_f64().ok_or(EvalError::Failed)?.to_radians().sin(),
        ("cos", [v]) => v.as_f64().ok_or(EvalError::Failed)?.to_radians().cos(),
        ("tan", [v]) => v.as_f64().ok_or(EvalError::Failed)?.to_radians().tan(),
        ("asin", [v]) => v.as_f64().ok_or(EvalError::Failed)?.asin().to_degrees(),
        ("acos", [v]) => v.as_f64().ok_or(EvalError::Failed)?.acos().to_degrees(),
        ("atan", [v]) => v.as_f64().ok_or(EvalError::Failed)?.atan().to_degrees(),
        ("atan2", [y, x]) => y
            .as_f64()
            .ok_or(EvalError::Failed)?
            .atan2(x.as_f64().ok_or(EvalError::Failed)?)
            .to_degrees(),
        ("floor", [v]) => v.as_f64().ok_or(EvalError::Failed)?.floor(),
        ("ceil", [v]) => v.as_f64().ok_or(EvalError::Failed)?.ceil(),
        ("round", [v]) => v.as_f64().ok_or(EvalError::Failed)?.round(),
        ("sqrt", [v]) => v.as_f64().ok_or(EvalError::Failed)?.sqrt(),
        ("exp", [v]) => v.as_f64().ok_or(EvalError::Failed)?.exp(),
        ("ln", [v]) => v.as_f64().ok_or(EvalError::Failed)?.ln(),
        ("log", [v]) => v.as_f64().ok_or(EvalError::Failed)?.log10(),
        ("pow", [a, b]) => a
            .as_f64()
            .ok_or(EvalError::Failed)?
            .powf(b.as_f64().ok_or(EvalError::Failed)?),
        ("norm", [v]) => {
            let items = v.as_vec().ok_or(EvalError::Failed)?;
            let mut sum = 0.0_f64;
            for item in items {
                let x = item.as_f64().ok_or(EvalError::Failed)?;
                sum += x * x;
            }
            sum.sqrt()
        }
        ("len", [v]) => {
            let count = match v {
                Value::Vector(items) => items.len(),
                Value::String(s) => s.chars().count(),
                Value::Range { start, step, end } => {
                    range_len(*start, *step, *end).ok_or(EvalError::Failed)?
                }
                _ => return Err(EvalError::Failed),
            };
            f64::from(u32::try_from(count).map_err(|_| EvalError::Failed)?)
        }
        ("min", items) if !items.is_empty() => {
            let slice = match items {
                [Value::Vector(inner)] if !inner.is_empty() => inner.as_slice(),
                _ => items,
            };
            let mut best = slice
                .first()
                .ok_or(EvalError::Failed)?
                .as_f64()
                .ok_or(EvalError::Failed)?;
            for item in slice.iter().skip(1) {
                let v = item.as_f64().ok_or(EvalError::Failed)?;
                if v < best {
                    best = v;
                }
            }
            best
        }
        ("max", items) if !items.is_empty() => {
            let slice = match items {
                [Value::Vector(inner)] if !inner.is_empty() => inner.as_slice(),
                _ => items,
            };
            let mut best = slice
                .first()
                .ok_or(EvalError::Failed)?
                .as_f64()
                .ok_or(EvalError::Failed)?;
            for item in slice.iter().skip(1) {
                let v = item.as_f64().ok_or(EvalError::Failed)?;
                if v > best {
                    best = v;
                }
            }
            best
        }
        _ => return Err(EvalError::Unsupported),
    };
    result
        .is_finite()
        .then_some(Value::Number(result))
        .ok_or(EvalError::Failed)
}

fn eval_concat(vals: Vec<Value>) -> Result<Value, EvalError> {
    let mut out = Vec::new();
    for val in vals {
        match val {
            Value::Vector(items) => {
                let new_len = out
                    .len()
                    .checked_add(items.len())
                    .ok_or(EvalError::CapExceeded)?;
                if new_len > MAX_EVAL_VECTOR_LEN {
                    return Err(EvalError::CapExceeded);
                }
                out.extend(items);
            }
            other => {
                if out.len() >= MAX_EVAL_VECTOR_LEN {
                    return Err(EvalError::CapExceeded);
                }
                out.push(other);
            }
        }
    }
    Ok(Value::Vector(out))
}

fn eval_cross(vals: &[Value]) -> Result<Value, EvalError> {
    let [a, b] = vals else {
        return Err(EvalError::Failed);
    };
    let av = a.as_vec().ok_or(EvalError::Failed)?;
    let bv = b.as_vec().ok_or(EvalError::Failed)?;
    match (av, bv) {
        ([ax, ay], [bx, by]) => {
            let res = ax.as_f64().ok_or(EvalError::Failed)?
                * by.as_f64().ok_or(EvalError::Failed)?
                - ay.as_f64().ok_or(EvalError::Failed)? * bx.as_f64().ok_or(EvalError::Failed)?;
            finite_num(res).ok_or(EvalError::Failed)
        }
        ([ax, ay, az], [bx, by, bz]) => {
            let (ax, ay, az) = (
                ax.as_f64().ok_or(EvalError::Failed)?,
                ay.as_f64().ok_or(EvalError::Failed)?,
                az.as_f64().ok_or(EvalError::Failed)?,
            );
            let (bx, by, bz) = (
                bx.as_f64().ok_or(EvalError::Failed)?,
                by.as_f64().ok_or(EvalError::Failed)?,
                bz.as_f64().ok_or(EvalError::Failed)?,
            );
            let cx = ay * bz - az * by;
            let cy = az * bx - ax * bz;
            let cz = ax * by - ay * bx;
            if cx.is_finite() && cy.is_finite() && cz.is_finite() {
                Ok(Value::Vector(vec![
                    Value::Number(cx),
                    Value::Number(cy),
                    Value::Number(cz),
                ]))
            } else {
                Err(EvalError::Failed)
            }
        }
        _ => Err(EvalError::Failed),
    }
}

fn format_value_into(val: &Value, out: &mut String) -> Result<(), EvalError> {
    if out.len() >= MAX_EVAL_VECTOR_LEN {
        return Err(EvalError::CapExceeded);
    }
    match val {
        Value::Number(n) => {
            if n.fract() == 0.0 && n.abs() < 1e15 {
                let s = format!("{n:.0}");
                out.push_str(if s == "-0" { "0" } else { s.as_str() });
            } else {
                write!(out, "{n}").map_err(|_| EvalError::Failed)?;
            }
        }
        Value::Bool(b) => out.push_str(if *b { "true" } else { "false" }),
        Value::String(s) => out.push_str(s),
        Value::Undef => out.push_str("undef"),
        Value::Function(_) => out.push_str("function"),
        Value::Range { start, step, end } => {
            write!(out, "[{start} : {step} : {end}]").map_err(|_| EvalError::Failed)?;
        }
        Value::Vector(items) => {
            out.push('[');
            for (idx, item) in items.iter().enumerate() {
                if idx > 0 {
                    out.push_str(", ");
                }
                if let Value::String(s) = item {
                    out.push('"');
                    out.push_str(s);
                    out.push('"');
                } else {
                    format_value_into(item, out)?;
                }
            }
            out.push(']');
        }
    }
    Ok(())
}

fn eval_chr(vals: &[Value]) -> Result<Value, EvalError> {
    let mut out = String::new();
    for val in vals {
        match val {
            Value::Number(n) => push_codepoint(*n, &mut out)?,
            Value::Vector(items) => {
                for item in items {
                    let n = item.as_f64().ok_or(EvalError::Failed)?;
                    push_codepoint(n, &mut out)?;
                }
            }
            Value::Range { start, step, end } => {
                let count = range_len(*start, *step, *end).ok_or(EvalError::Failed)?;
                if count > MAX_EVAL_VECTOR_LEN {
                    return Err(EvalError::CapExceeded);
                }
                for k in 0..count {
                    let k_f = f64::from(u32::try_from(k).map_err(|_| EvalError::CapExceeded)?);
                    push_codepoint(start + step * k_f, &mut out)?;
                }
            }
            _ => return Err(EvalError::Failed),
        }
    }
    Ok(Value::String(out))
}

fn push_codepoint(value: f64, out: &mut String) -> Result<(), EvalError> {
    if out.len() >= MAX_EVAL_VECTOR_LEN {
        return Err(EvalError::CapExceeded);
    }
    let idx = usize_from_nonneg_exact_f64(value).ok_or(EvalError::Failed)?;
    let cp = u32::try_from(idx).map_err(|_| EvalError::Failed)?;
    let ch = char::from_u32(cp).ok_or(EvalError::Failed)?;
    out.push(ch);
    Ok(())
}

fn eval_lookup(vals: &[Value]) -> Result<Value, EvalError> {
    let [key_val, table_val] = vals else {
        return Err(EvalError::Failed);
    };
    let key = key_val.as_f64().ok_or(EvalError::Failed)?;
    let rows = table_val.as_vec().ok_or(EvalError::Failed)?;
    if rows.is_empty() {
        return Ok(Value::Undef);
    }
    let mut pairs: Vec<(f64, f64)> = Vec::with_capacity(rows.len());
    for row in rows {
        let [k, v] = row.as_vec2().ok_or(EvalError::Failed)?;
        pairs.push((k, v));
    }
    let mut lower: Option<(f64, f64)> = None;
    let mut upper: Option<(f64, f64)> = None;
    for &(k, v) in &pairs {
        if (k - key).abs() <= LOOKUP_KEY_TOL {
            return finite_num(v).ok_or(EvalError::Failed);
        }
        if k < key && lower.is_none_or(|(lk, _)| k > lk) {
            lower = Some((k, v));
        }
        if k > key && upper.is_none_or(|(uk, _)| k < uk) {
            upper = Some((k, v));
        }
    }
    let result = match (lower, upper) {
        (Some((lk, lv)), Some((uk, uv))) => {
            let t = (key - lk) / (uk - lk);
            lv + t * (uv - lv)
        }
        (None, Some((_, uv))) => uv,
        (Some((_, lv)), None) => lv,
        (None, None) => return Ok(Value::Undef),
    };
    finite_num(result).ok_or(EvalError::Failed)
}

fn eval_search(vals: &[Value]) -> Result<Value, EvalError> {
    if vals.len() < 2 || vals.len() > 4 {
        return Err(EvalError::Failed);
    }
    let match_val = &vals[0];
    let target = &vals[1];
    let num_returns = match vals.get(2) {
        Some(v) => usize_from_nonneg_exact_f64(v.as_f64().ok_or(EvalError::Failed)?)
            .ok_or(EvalError::Failed)?,
        None => 1,
    };
    let index_col = match vals.get(3) {
        Some(v) => usize_from_nonneg_exact_f64(v.as_f64().ok_or(EvalError::Failed)?)
            .ok_or(EvalError::Failed)?,
        None => 0,
    };

    let queries: Vec<Value> = match match_val {
        Value::String(s) => s.chars().map(|c| Value::String(c.to_string())).collect(),
        Value::Vector(items) => items.clone(),
        other => vec![other.clone()],
    };
    if queries.len() > MAX_EVAL_VECTOR_LEN {
        return Err(EvalError::CapExceeded);
    }

    let mut results = Vec::with_capacity(queries.len());
    for query in &queries {
        let matches = search_single(query, target, num_returns, index_col)?;
        if num_returns == 1 {
            results.push(matches.into_iter().next().unwrap_or(Value::Vector(vec![])));
        } else {
            results.push(Value::Vector(matches));
        }
    }
    Ok(Value::Vector(results))
}

fn search_single(
    query: &Value,
    target: &Value,
    num_returns: usize,
    index_col: usize,
) -> Result<Vec<Value>, EvalError> {
    let mut found = Vec::new();
    match target {
        Value::String(s) => {
            let Some(needle) = query.as_str() else {
                return Ok(found);
            };
            for (idx, ch) in s.chars().enumerate() {
                if needle.len() == ch.len_utf8() && needle.starts_with(ch) {
                    let idx_f = f64::from(u32::try_from(idx).map_err(|_| EvalError::Failed)?);
                    found.push(Value::Number(idx_f));
                    if num_returns > 0 && found.len() >= num_returns {
                        break;
                    }
                }
            }
        }
        Value::Vector(items) => {
            for (idx, item) in items.iter().enumerate() {
                let candidate = match item {
                    Value::Vector(row) => row.get(index_col),
                    other if index_col == 0 => Some(other),
                    _ => None,
                };
                if candidate == Some(query) {
                    let idx_f = f64::from(u32::try_from(idx).map_err(|_| EvalError::Failed)?);
                    found.push(Value::Number(idx_f));
                    if num_returns > 0 && found.len() >= num_returns {
                        break;
                    }
                }
            }
        }
        _ => return Err(EvalError::Failed),
    }
    Ok(found)
}

/// Parses an `OpenSCAD` `color(...)` argument into a CADIR [`Color`].
pub(crate) fn parse_color_arg(color: &Value, alpha: Option<&Value>) -> Option<Color> {
    let override_a = alpha.and_then(Value::as_f64);
    if let Some(vec) = color.as_vec() {
        return match vec {
            [red, green, blue] => Color::new(
                red.as_f64()?,
                green.as_f64()?,
                blue.as_f64()?,
                override_a.unwrap_or(1.0),
            ),
            [red, green, blue, alpha_val] => Color::new(
                red.as_f64()?,
                green.as_f64()?,
                blue.as_f64()?,
                override_a.unwrap_or(alpha_val.as_f64()?),
            ),
            _ => None,
        };
    }
    let name = color.as_str()?.trim();
    if let Some(hex) = name.strip_prefix('#') {
        return parse_hex_color(hex, override_a);
    }
    let lower = name.to_ascii_lowercase();
    let (r, g, b) = match lower.as_str() {
        "black" => (0.0, 0.0, 0.0),
        "white" => (1.0, 1.0, 1.0),
        "red" => (1.0, 0.0, 0.0),
        "green" => (0.0, 0.501_960_784_313_725_5, 0.0),
        "lime" => (0.0, 1.0, 0.0),
        "blue" => (0.0, 0.0, 1.0),
        "yellow" => (1.0, 1.0, 0.0),
        "cyan" | "aqua" => (0.0, 1.0, 1.0),
        "magenta" | "fuchsia" => (1.0, 0.0, 1.0),
        "gray" | "grey" => (
            0.501_960_784_313_725_5,
            0.501_960_784_313_725_5,
            0.501_960_784_313_725_5,
        ),
        "silver" => (
            0.752_941_176_470_588_2,
            0.752_941_176_470_588_2,
            0.752_941_176_470_588_2,
        ),
        "orange" => (1.0, 0.647_058_823_529_411_8, 0.0),
        "purple" => (0.501_960_784_313_725_5, 0.0, 0.501_960_784_313_725_5),
        "navy" => (0.0, 0.0, 0.501_960_784_313_725_5),
        "teal" => (0.0, 0.501_960_784_313_725_5, 0.501_960_784_313_725_5),
        "maroon" => (0.501_960_784_313_725_5, 0.0, 0.0),
        "olive" => (0.501_960_784_313_725_5, 0.501_960_784_313_725_5, 0.0),
        "gold" => (1.0, 0.843_137_254_901_960_8, 0.0),
        "steelblue" => (
            0.274_509_803_921_568_65,
            0.509_803_921_568_627_4,
            0.705_882_352_941_176_5,
        ),
        _ => return None,
    };
    Color::new(r, g, b, override_a.unwrap_or(1.0))
}

fn parse_hex_color(hex: &str, override_a: Option<f64>) -> Option<Color> {
    let bytes = hex.as_bytes();
    let (r, g, b, a) = match bytes.len() {
        6 => {
            let r = u8::from_str_radix(&hex[0..2], 16).ok()?;
            let g = u8::from_str_radix(&hex[2..4], 16).ok()?;
            let b = u8::from_str_radix(&hex[4..6], 16).ok()?;
            (
                f64::from(r) / 255.0,
                f64::from(g) / 255.0,
                f64::from(b) / 255.0,
                1.0,
            )
        }
        8 => {
            let r = u8::from_str_radix(&hex[0..2], 16).ok()?;
            let g = u8::from_str_radix(&hex[2..4], 16).ok()?;
            let b = u8::from_str_radix(&hex[4..6], 16).ok()?;
            let a = u8::from_str_radix(&hex[6..8], 16).ok()?;
            (
                f64::from(r) / 255.0,
                f64::from(g) / 255.0,
                f64::from(b) / 255.0,
                f64::from(a) / 255.0,
            )
        }
        _ => return None,
    };
    Color::new(r, g, b, override_a.unwrap_or(a))
}

#[cfg(test)]
mod tests {
    use cadmpeg_ir::math::Vector3;

    use super::{EvalBudget, EvalEnv, EvalError, FunctionDef, Mat4, Value};
    use crate::ast::{BinaryOp, CallArg, Expr, FormalParam, ListCompElem};

    #[test]
    fn evaluates_arithmetic_and_degree_trig() {
        let mut env = EvalEnv::new();
        env.insert("w".to_owned(), Value::Number(10.0));
        let expr = Expr::Binary {
            op: BinaryOp::Add,
            left: Box::new(Expr::Ident("w".to_owned())),
            right: Box::new(Expr::Call {
                name: "sin".to_owned(),
                args: vec![CallArg {
                    name: None,
                    value: Expr::Number(90.0),
                }],
            }),
        };
        let Value::Number(v) = env.eval(&expr).expect("eval") else {
            panic!("expected number");
        };
        assert!((v - 11.0).abs() < 1e-12);
    }

    #[test]
    fn evaluates_recursive_function_with_dynamic_special_var() {
        let mut env = EvalEnv::new();
        env.insert("$scale".to_owned(), Value::Number(2.0));
        env.register_function(
            "fact".to_owned(),
            FunctionDef {
                params: vec![FormalParam {
                    name: "n".to_owned(),
                    default: None,
                }],
                body: Expr::Ternary {
                    cond: Box::new(Expr::Binary {
                        op: BinaryOp::Le,
                        left: Box::new(Expr::Ident("n".to_owned())),
                        right: Box::new(Expr::Number(1.0)),
                    }),
                    then_expr: Box::new(Expr::Ident("$scale".to_owned())),
                    else_expr: Box::new(Expr::Binary {
                        op: BinaryOp::Mul,
                        left: Box::new(Expr::Ident("n".to_owned())),
                        right: Box::new(Expr::Call {
                            name: "fact".to_owned(),
                            args: vec![CallArg {
                                name: None,
                                value: Expr::Binary {
                                    op: BinaryOp::Sub,
                                    left: Box::new(Expr::Ident("n".to_owned())),
                                    right: Box::new(Expr::Number(1.0)),
                                },
                            }],
                        }),
                    }),
                },
            },
        );
        let call = Expr::Call {
            name: "fact".to_owned(),
            args: vec![CallArg {
                name: None,
                value: Expr::Number(4.0),
            }],
        };
        assert_eq!(env.eval(&call), Some(Value::Number(48.0)));

        // Unbounded recursion triggers CapExceeded.
        let deep = Expr::Call {
            name: "fact".to_owned(),
            args: vec![CallArg {
                name: None,
                value: Expr::Number(100.0),
            }],
        };
        let mut budget = EvalBudget::default();
        assert_eq!(
            env.eval_checked(&deep, &mut budget),
            Err(EvalError::CapExceeded)
        );
    }

    #[test]
    fn evaluates_list_comprehension_and_let() {
        let env = EvalEnv::new();
        let expr = Expr::ListComp(vec![ListCompElem::For {
            bindings: vec![CallArg {
                name: Some("i".to_owned()),
                value: Expr::Range {
                    start: Box::new(Expr::Number(0.0)),
                    step: None,
                    end: Box::new(Expr::Number(3.0)),
                },
            }],
            body: Box::new(ListCompElem::If {
                cond: Expr::Binary {
                    op: BinaryOp::Ne,
                    left: Box::new(Expr::Ident("i".to_owned())),
                    right: Box::new(Expr::Number(2.0)),
                },
                then_elem: Box::new(ListCompElem::Let {
                    bindings: vec![CallArg {
                        name: Some("y".to_owned()),
                        value: Expr::Binary {
                            op: BinaryOp::Mul,
                            left: Box::new(Expr::Ident("i".to_owned())),
                            right: Box::new(Expr::Number(10.0)),
                        },
                    }],
                    body: Box::new(ListCompElem::Value(Expr::Ident("y".to_owned()))),
                }),
                else_elem: None,
            }),
        }]);
        assert_eq!(
            env.eval(&expr),
            Some(Value::Vector(vec![
                Value::Number(0.0),
                Value::Number(10.0),
                Value::Number(30.0),
            ]))
        );
    }

    #[test]
    fn rigid_frame_accepts_translation_and_rotation_rejects_scale_and_mirror() {
        let tr = Mat4::translate([10.0, 20.0, 30.0])
            .expect("translate")
            .mul(&Mat4::rotate_euler_deg([0.0, 0.0, 90.0]).expect("rotate"))
            .expect("mul");
        let frame = tr.rigid_frame().expect("rigid frame");
        let resolved = frame.resolved.expect("resolved frame");
        assert!((resolved.origin.get().x - 10.0).abs() < 1e-12);
        assert!((Vector3::from(resolved.x_axis).y - 1.0).abs() < 1e-12);

        let scaled = Mat4::scale([2.0, 1.0, 1.0]).expect("scale");
        assert!(scaled.rigid_frame().is_none());

        let mirrored = Mat4::mirror([1.0, 0.0, 0.0]).expect("mirror");
        assert!(mirrored.det3() < 0.0);
        assert!(mirrored.rigid_frame().is_none());
    }

    #[test]
    fn exact_nonrigid_primitive_resolution() {
        let aniso = Mat4::scale([2.0, 3.0, 4.0]).expect("scale");
        let (box_pl, box_dims) = aniso.resolve_box_transform([10.0, 5.0, 2.0]).expect("box");
        assert!(box_pl.is_none());
        assert_eq!(box_dims, [20.0, 15.0, 8.0]);
        assert!(aniso.resolve_sphere_transform(5.0).is_none());
        assert!(aniso.resolve_cylinder_transform(10.0, 2.0, 2.0).is_none());

        let cyl_scale = Mat4::scale([2.0, 2.0, 3.0]).expect("scale");
        let (_, h, r1, r2) = cyl_scale
            .resolve_cylinder_transform(10.0, 4.0, 2.0)
            .expect("cyl");
        assert!((h - 30.0).abs() < 1e-12);
        assert!((r1 - 8.0).abs() < 1e-12);
        assert!((r2 - 4.0).abs() < 1e-12);

        let mir_x = Mat4::mirror([1.0, 0.0, 0.0]).expect("mirror");
        let (m_box, m_dims) = mir_x
            .resolve_box_transform([10.0, 20.0, 30.0])
            .expect("mir box");
        let origin = m_box
            .expect("shifted origin")
            .resolved
            .expect("frame")
            .origin
            .get();
        assert!((origin.x - (-10.0)).abs() < 1e-12);
        assert_eq!(m_dims, [10.0, 20.0, 30.0]);
        let (m_sph, m_r) = mir_x.resolve_sphere_transform(5.0).expect("mir sphere");
        assert!(m_sph.is_none());
        assert!((m_r - 5.0).abs() < 1e-12);
    }
}
