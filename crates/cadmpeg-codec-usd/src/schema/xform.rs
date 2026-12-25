// SPDX-License-Identifier: Apache-2.0
//! The transform-op stack of a xformable prim.
//!
//! `xformOpOrder` names the ops; the first op is outermost. A matrix here
//! acts on column vectors: a point `p` maps to `M · p`. USD writes matrices
//! for row vectors, so a `transform` op value is transposed on read.

use crate::schema::{attribute, tokens, Issues};
use crate::stage::Prim;
use cadmpeg_ir::math::portable::Portable;
use cadmpeg_ir::transform::Transform;
use cadmpeg_ir::units::ProperRigidTransform;

/// Prefix of an inverted op in `xformOpOrder`.
const INVERT_PREFIX: &str = "!invert!";
/// The `xformOpOrder` entry that drops the parent transform.
const RESET_XFORM_STACK: &str = "!resetXformStack!";
/// Namespace of transform-op attributes.
const OP_NAMESPACE: &str = "xformOp:";

/// The local transform of a prim.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct LocalTransform {
    pub(crate) matrix: Transform,
    /// The prim drops its parent's transform.
    pub(crate) resets_stack: bool,
}

/// Why an op stack does not resolve, with the reason.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum XformError {
    /// The stack breaks the op rules of §11.4.
    Malformed(String),
    /// The stack has no affine map that the decoder transfers.
    Unread(String),
}

/// The affine map of `rows`, where every coefficient is finite.
fn finite(rows: [[f64; 4]; 3]) -> Result<Transform, XformError> {
    Transform::affine(rows).ok_or_else(not_finite)
}

fn not_finite() -> XformError {
    XformError::Unread("the op stack is not finite".to_owned())
}

/// `left · right`.
fn compose(left: Transform, right: Transform) -> Result<Transform, XformError> {
    left.compose(right).map_err(|_| not_finite())
}

fn translation([x, y, z]: [f64; 3]) -> Result<Transform, XformError> {
    finite([[1.0, 0.0, 0.0, x], [0.0, 1.0, 0.0, y], [0.0, 0.0, 1.0, z]])
}

fn scaling([x, y, z]: [f64; 3]) -> Result<Transform, XformError> {
    finite([[x, 0.0, 0.0, 0.0], [0.0, y, 0.0, 0.0], [0.0, 0.0, z, 0.0]])
}

/// Rotation by `degrees` about axis `axis` (0, 1, 2 for X, Y, Z).
fn rotation(axis: usize, degrees: f64) -> Result<Transform, XformError> {
    let (sin, cos) = degrees.to_radians().portable_sin_cos();
    finite(match axis {
        0 => [
            [1.0, 0.0, 0.0, 0.0],
            [0.0, cos, -sin, 0.0],
            [0.0, sin, cos, 0.0],
        ],
        1 => [
            [cos, 0.0, sin, 0.0],
            [0.0, 1.0, 0.0, 0.0],
            [-sin, 0.0, cos, 0.0],
        ],
        _ => [
            [cos, -sin, 0.0, 0.0],
            [sin, cos, 0.0, 0.0],
            [0.0, 0.0, 1.0, 0.0],
        ],
    })
}

/// The axis index of an axis letter.
fn axis(letter: u8) -> Option<usize> {
    match letter {
        b'X' => Some(0),
        b'Y' => Some(1),
        b'Z' => Some(2),
        _ => None,
    }
}

/// The axis that the last letter of a single-axis op type names.
fn axis_of(op_type: &str) -> Result<usize, String> {
    op_type
        .as_bytes()
        .last()
        .copied()
        .and_then(axis)
        .ok_or_else(|| format!("unknown op `{op_type}`"))
}

/// The matrix of one op from its type token and value components.
fn op_matrix(op_type: &str, components: &[f64]) -> Result<Transform, XformError> {
    let vector3 = || match components {
        [x, y, z] => Ok([*x, *y, *z]),
        _ => Err(XformError::Malformed(format!(
            "`{op_type}` needs three components"
        ))),
    };
    let scalar = || match components {
        [value] => Ok(*value),
        _ => Err(XformError::Malformed(format!(
            "`{op_type}` needs one component"
        ))),
    };
    let axis_index = |op_type: &str| axis_of(op_type).map_err(XformError::Malformed);
    let unknown = || XformError::Malformed(format!("unknown op `{op_type}`"));
    match op_type {
        "translate" => translation(vector3()?),
        "scale" => scaling(vector3()?),
        "orient" => match components {
            [w, x, y, z] => ProperRigidTransform::from_quaternion([*w, *x, *y, *z])
                .map(Transform::from)
                .ok_or_else(|| XformError::Unread("`orient` has a zero quaternion".to_owned())),
            _ => Err(XformError::Malformed(
                "`orient` needs a quaternion".to_owned(),
            )),
        },
        "transform" => match components {
            [m00, m01, m02, m03, m10, m11, m12, m13, m20, m21, m22, m23, m30, m31, m32, w] => {
                if *m03 != 0.0 || *m13 != 0.0 || *m23 != 0.0 || *w == 0.0 {
                    return Err(XformError::Unread("`transform` is not affine".to_owned()));
                }
                finite([
                    [*m00 / w, *m10 / w, *m20 / w, *m30 / w],
                    [*m01 / w, *m11 / w, *m21 / w, *m31 / w],
                    [*m02 / w, *m12 / w, *m22 / w, *m32 / w],
                ])
            }
            _ => Err(XformError::Malformed(
                "`transform` needs a 4x4 matrix".to_owned(),
            )),
        },
        "translateX" | "translateY" | "translateZ" => {
            let mut offset = [0.0; 3];
            offset[axis_index(op_type)?] = scalar()?;
            translation(offset)
        }
        "scaleX" | "scaleY" | "scaleZ" => {
            let mut factors = [1.0; 3];
            factors[axis_index(op_type)?] = scalar()?;
            scaling(factors)
        }
        "rotateX" | "rotateY" | "rotateZ" => rotation(axis_index(op_type)?, scalar()?),
        _ => {
            let order = op_type
                .strip_prefix("rotate")
                .filter(|order| order.len() == 3)
                .ok_or_else(unknown)?
                .as_bytes();
            let [Some(a), Some(b), Some(c)] = [order[0], order[1], order[2]].map(axis) else {
                return Err(unknown());
            };
            let angles = vector3()?;
            let first = rotation(a, angles[a])?;
            let second = rotation(b, angles[b])?;
            let third = rotation(c, angles[c])?;
            compose(compose(third, second)?, first)
        }
    }
}

/// The local transform of `prim`, in scene units. A prim with no
/// `xformOpOrder` has the identity transform.
pub(crate) fn local_transform(
    prim: &Prim<'_>,
    issues: &mut Issues,
) -> Result<LocalTransform, XformError> {
    let mut local = LocalTransform {
        matrix: Transform::identity(),
        resets_stack: false,
    };
    let Some(order) = tokens(prim, "xformOpOrder", issues) else {
        return Ok(local);
    };
    for (position, entry) in order.iter().enumerate() {
        if entry == RESET_XFORM_STACK {
            if position != 0 {
                return Err(XformError::Malformed(format!(
                    "`{RESET_XFORM_STACK}` is entry {position} of xformOpOrder, not the first"
                )));
            }
            local.resets_stack = true;
            continue;
        }
        let (inverted, name) = match entry.strip_prefix(INVERT_PREFIX) {
            Some(name) => (true, name),
            None => (false, entry.as_str()),
        };
        let Some(op) = name.strip_prefix(OP_NAMESPACE) else {
            return Err(XformError::Malformed(format!(
                "`{entry}` is not a transform op"
            )));
        };
        let op_type = op.split(':').next().unwrap_or(op);
        let Some(value) = attribute(prim, name, issues) else {
            continue;
        };
        let components = value
            .numbers()
            .ok_or_else(|| XformError::Malformed(format!("op `{name}` has no numeric value")))?;
        let matrix = op_matrix(op_type, &components)?;
        let matrix = if inverted {
            matrix
                .try_inverse_affine()
                .map_err(|_| XformError::Unread(format!("op `{name}` is not invertible")))?
        } else {
            matrix
        };
        local.matrix = compose(local.matrix, matrix)?;
    }
    Ok(local)
}

#[cfg(test)]
mod tests;
