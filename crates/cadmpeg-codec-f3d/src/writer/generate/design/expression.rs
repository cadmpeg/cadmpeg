// SPDX-License-Identifier: Apache-2.0
//! Fusion parameter expression text and generated parameter caches.

use cadmpeg_ir::design::dimension::ParameterRef;
use cadmpeg_ir::design::expr::Node;
use cadmpeg_ir::design::expr_eval;
use cadmpeg_ir::design::expr_eval::{EvalError, Value};
use cadmpeg_ir::design::ids::ParameterId;

pub(super) use crate::design::parameters::{
    fusion_literal as literal, fusion_unit, quantity_literal,
};

/// The value of `node` in canonical units,
/// with each reference's value as `value` gives it. The value is NaN where a
/// step of the arithmetic is not finite.
pub(super) fn evaluate(
    node: &Node<ParameterRef>,
    value: &impl Fn(&ParameterId) -> Option<Value>,
) -> Option<f64> {
    match expr_eval::evaluate(node, &mut |reference| value(reference.local()?)) {
        Ok(Value::Number { value, .. }) => Some(value.get()),
        Err(EvalError::Domain(_)) => Some(f64::NAN),
        _ => None,
    }
}
