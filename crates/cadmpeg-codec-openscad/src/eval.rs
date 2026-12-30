// SPDX-License-Identifier: Apache-2.0
//! Bounded pure expression evaluation and 4x4 affine transform math for `OpenSCAD`.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::BTreeMap;
use std::f64::consts::PI;

use cadmpeg_ir::design::construction::{kinds, Construction, FrameValue};
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::scalar::{FinitePoint3, UnitVector3};
use cadmpeg_ir::topology::Color;

use crate::ast::{BinaryOp, CallArg, Expr, UnaryOp};

/// Maximum recursion depth for pure constant expression evaluation.
// resource-cap: MAX_EVAL_DEPTH = 2
const MAX_EVAL_DEPTH: usize = 32;

/// Maximum vector elements produced by a single pure expression evaluation.
// resource-cap: MAX_EVAL_VECTOR_LEN = 2
const MAX_EVAL_VECTOR_LEN: usize = 100_000;

/// Tolerance for checking orthonormality and determinant +1 of a rigid 4x4 frame.
const FRAME_ORTHO_TOL: f64 = 1e-6;

/// Minimum axis length accepted for `rotate(a, v)` or `mirror(v)`.
const MIN_AXIS_NORM: f64 = 1e-12;

/// Evaluated `OpenSCAD` value.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Value {
    Number(f64),
    Bool(bool),
    String(String),
    Undef,
    Vector(Vec<Self>),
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
            Self::Undef => false,
        }
    }
}

/// Top-level parameter binding environment.
#[derive(Debug, Default, Clone)]
pub(crate) struct EvalEnv {
    bindings: BTreeMap<String, Value>,
}

impl EvalEnv {
    pub(crate) fn new() -> Self {
        let mut bindings = BTreeMap::new();
        bindings.insert("PI".to_owned(), Value::Number(PI));
        Self { bindings }
    }

    pub(crate) fn insert(&mut self, name: String, value: Value) {
        self.bindings.insert(name, value);
    }

    pub(crate) fn get(&self, name: &str) -> Option<&Value> {
        self.bindings.get(name)
    }

    pub(crate) fn eval(&self, expr: &Expr) -> Option<Value> {
        self.eval_depth(expr, 0)
    }

    fn eval_depth(&self, expr: &Expr, depth: usize) -> Option<Value> {
        if depth >= MAX_EVAL_DEPTH {
            return None;
        }
        let next = depth.checked_add(1)?;
        match expr {
            Expr::Number(n) => n.is_finite().then_some(Value::Number(*n)),
            Expr::Bool(b) => Some(Value::Bool(*b)),
            Expr::String(s) => Some(Value::String(s.clone())),
            Expr::Undef => Some(Value::Undef),
            Expr::Ident(name) => self.get(name).cloned(),
            Expr::Vector(items) => {
                if items.len() > MAX_EVAL_VECTOR_LEN {
                    return None;
                }
                let mut out = Vec::with_capacity(items.len());
                for item in items {
                    out.push(self.eval_depth(item, next)?);
                }
                Some(Value::Vector(out))
            }
            Expr::Range { .. } | Expr::Let { .. } | Expr::Unsupported(_) => None,
            Expr::Unary { op, operand } => {
                let val = self.eval_depth(operand, next)?;
                match op {
                    UnaryOp::Plus => Some(Value::Number(val.as_f64()?)),
                    UnaryOp::Neg => match val {
                        Value::Number(v) => {
                            let neg = -v;
                            neg.is_finite().then_some(Value::Number(neg))
                        }
                        Value::Vector(items) => {
                            let mut out = Vec::with_capacity(items.len());
                            for item in items {
                                let n = -item.as_f64()?;
                                if !n.is_finite() {
                                    return None;
                                }
                                out.push(Value::Number(n));
                            }
                            Some(Value::Vector(out))
                        }
                        _ => None,
                    },
                    UnaryOp::Not => Some(Value::Bool(!val.truthy())),
                }
            }
            Expr::Binary { op, left, right } => {
                let lhs = self.eval_depth(left, next)?;
                let rhs = self.eval_depth(right, next)?;
                eval_binary(*op, &lhs, &rhs)
            }
            Expr::Ternary {
                cond,
                then_expr,
                else_expr,
            } => {
                let cond_val = self.eval_depth(cond, next)?;
                if cond_val.truthy() {
                    self.eval_depth(then_expr, next)
                } else {
                    self.eval_depth(else_expr, next)
                }
            }
            Expr::Index { target, index } => {
                let container = self.eval_depth(target, next)?;
                let idx_f = self.eval_depth(index, next)?.as_f64()?;
                if idx_f < 0.0 || idx_f.fract() != 0.0 {
                    return None;
                }
                let idx = usize_from_nonneg_exact_f64(idx_f)?;
                match container {
                    Value::Vector(items) => items.get(idx).cloned(),
                    Value::String(s) => s.chars().nth(idx).map(|ch| Value::String(ch.to_string())),
                    _ => None,
                }
            }
            Expr::Member { target, field } => {
                let container = self.eval_depth(target, next)?;
                let items = container.as_vec()?;
                let idx = match field.as_str() {
                    "x" => 0,
                    "y" => 1,
                    "z" => 2,
                    _ => return None,
                };
                items.get(idx).cloned()
            }
            Expr::Call { name, args } => self.eval_builtin_call(name, args, next),
        }
    }

    fn eval_builtin_call(&self, name: &str, args: &[CallArg], depth: usize) -> Option<Value> {
        if args.iter().any(|arg| arg.name.is_some()) {
            return None;
        }
        let mut vals = Vec::with_capacity(args.len());
        for arg in args {
            vals.push(self.eval_depth(&arg.value, depth)?);
        }
        let result = match (name, vals.as_slice()) {
            ("abs", [v]) => v.as_f64()?.abs(),
            ("sign", [v]) => {
                let x = v.as_f64()?;
                if x > 0.0 {
                    1.0
                } else if x < 0.0 {
                    -1.0
                } else {
                    0.0
                }
            }
            // OpenSCAD trigonometric functions take and return degrees.
            ("sin", [v]) => v.as_f64()?.to_radians().sin(),
            ("cos", [v]) => v.as_f64()?.to_radians().cos(),
            ("tan", [v]) => v.as_f64()?.to_radians().tan(),
            ("asin", [v]) => v.as_f64()?.asin().to_degrees(),
            ("acos", [v]) => v.as_f64()?.acos().to_degrees(),
            ("atan", [v]) => v.as_f64()?.atan().to_degrees(),
            ("atan2", [y, x]) => y.as_f64()?.atan2(x.as_f64()?).to_degrees(),
            ("floor", [v]) => v.as_f64()?.floor(),
            ("ceil", [v]) => v.as_f64()?.ceil(),
            ("round", [v]) => v.as_f64()?.round(),
            ("sqrt", [v]) => v.as_f64()?.sqrt(),
            ("exp", [v]) => v.as_f64()?.exp(),
            ("ln", [v]) => v.as_f64()?.ln(),
            ("log", [v]) => v.as_f64()?.log10(),
            ("pow", [a, b]) => a.as_f64()?.powf(b.as_f64()?),
            ("norm", [v]) => {
                let items = v.as_vec()?;
                let mut sum = 0.0_f64;
                for item in items {
                    let x = item.as_f64()?;
                    sum += x * x;
                }
                sum.sqrt()
            }
            ("len", [v]) => {
                let count = match v {
                    Value::Vector(items) => items.len(),
                    Value::String(s) => s.chars().count(),
                    _ => return None,
                };
                f64::from(u32::try_from(count).ok()?)
            }
            ("min", items) if !items.is_empty() => {
                let slice = match items {
                    [Value::Vector(inner)] if !inner.is_empty() => inner.as_slice(),
                    _ => items,
                };
                let mut best = slice.first()?.as_f64()?;
                for item in slice.iter().skip(1) {
                    let v = item.as_f64()?;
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
                let mut best = slice.first()?.as_f64()?;
                for item in slice.iter().skip(1) {
                    let v = item.as_f64()?;
                    if v > best {
                        best = v;
                    }
                }
                best
            }
            _ => return None,
        };
        result.is_finite().then_some(Value::Number(result))
    }
}

fn usize_from_nonneg_exact_f64(value: f64) -> Option<usize> {
    if !value.is_finite() || value < 0.0 || value > f64::from(u32::MAX) || value.fract() != 0.0 {
        return None;
    }
    let formatted = format!("{value:.0}");
    formatted.parse::<usize>().ok()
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
    // Vector +/- vector and scalar * vector / vector * scalar / vector / scalar.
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

fn finite_num(v: f64) -> Option<Value> {
    v.is_finite().then_some(Value::Number(v))
}

/// Row-major 4x4 affine transformation matrix.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Mat4 {
    pub(crate) rows: [[f64; 4]; 4],
}

impl Mat4 {
    pub(crate) const IDENTITY: Self = Self {
        rows: [
            [1.0, 0.0, 0.0, 0.0],
            [0.0, 1.0, 0.0, 0.0],
            [0.0, 0.0, 1.0, 0.0],
            [0.0, 0.0, 0.0, 1.0],
        ],
    };

    pub(crate) fn from_rows(rows: [[f64; 4]; 4]) -> Option<Self> {
        for row in &rows {
            for &val in row {
                if !val.is_finite() {
                    return None;
                }
            }
        }
        Some(Self { rows })
    }

    pub(crate) fn translate(t: [f64; 3]) -> Option<Self> {
        Self::from_rows([
            [1.0, 0.0, 0.0, t[0]],
            [0.0, 1.0, 0.0, t[1]],
            [0.0, 0.0, 1.0, t[2]],
            [0.0, 0.0, 0.0, 1.0],
        ])
    }

    pub(crate) fn scale(s: [f64; 3]) -> Option<Self> {
        Self::from_rows([
            [s[0], 0.0, 0.0, 0.0],
            [0.0, s[1], 0.0, 0.0],
            [0.0, 0.0, s[2], 0.0],
            [0.0, 0.0, 0.0, 1.0],
        ])
    }

    pub(crate) fn mirror(normal: [f64; 3]) -> Option<Self> {
        let norm = (normal[0] * normal[0] + normal[1] * normal[1] + normal[2] * normal[2]).sqrt();
        if !norm.is_finite() || norm <= MIN_AXIS_NORM {
            return None;
        }
        let nx = normal[0] / norm;
        let ny = normal[1] / norm;
        let nz = normal[2] / norm;
        Self::from_rows([
            [1.0 - 2.0 * nx * nx, -2.0 * nx * ny, -2.0 * nx * nz, 0.0],
            [-2.0 * ny * nx, 1.0 - 2.0 * ny * ny, -2.0 * ny * nz, 0.0],
            [-2.0 * nz * nx, -2.0 * nz * ny, 1.0 - 2.0 * nz * nz, 0.0],
            [0.0, 0.0, 0.0, 1.0],
        ])
    }

    /// `OpenSCAD` `rotate([rx, ry, rz])` in degrees: `Rz(rz) * Ry(ry) * Rx(rx)`.
    pub(crate) fn rotate_euler_deg(deg: [f64; 3]) -> Option<Self> {
        let (sx, cx) = deg[0].to_radians().sin_cos();
        let (sy, cy) = deg[1].to_radians().sin_cos();
        let (sz, cz) = deg[2].to_radians().sin_cos();
        let rx = Self::from_rows([
            [1.0, 0.0, 0.0, 0.0],
            [0.0, cx, -sx, 0.0],
            [0.0, sx, cx, 0.0],
            [0.0, 0.0, 0.0, 1.0],
        ])?;
        let ry = Self::from_rows([
            [cy, 0.0, sy, 0.0],
            [0.0, 1.0, 0.0, 0.0],
            [-sy, 0.0, cy, 0.0],
            [0.0, 0.0, 0.0, 1.0],
        ])?;
        let rz = Self::from_rows([
            [cz, -sz, 0.0, 0.0],
            [sz, cz, 0.0, 0.0],
            [0.0, 0.0, 1.0, 0.0],
            [0.0, 0.0, 0.0, 1.0],
        ])?;
        rz.mul(&ry)?.mul(&rx)
    }

    /// `OpenSCAD` `rotate(a, v)` in degrees about axis `v` (Rodrigues' formula).
    pub(crate) fn rotate_axis_deg(angle_deg: f64, axis: [f64; 3]) -> Option<Self> {
        let norm = (axis[0] * axis[0] + axis[1] * axis[1] + axis[2] * axis[2]).sqrt();
        if !norm.is_finite() || norm <= MIN_AXIS_NORM {
            return None;
        }
        let ux = axis[0] / norm;
        let uy = axis[1] / norm;
        let uz = axis[2] / norm;
        let (s, c) = angle_deg.to_radians().sin_cos();
        let t = 1.0 - c;
        Self::from_rows([
            [
                t * ux * ux + c,
                t * ux * uy - uz * s,
                t * ux * uz + uy * s,
                0.0,
            ],
            [
                t * uy * ux + uz * s,
                t * uy * uy + c,
                t * uy * uz - ux * s,
                0.0,
            ],
            [
                t * uz * ux - uy * s,
                t * uz * uy + ux * s,
                t * uz * uz + c,
                0.0,
            ],
            [0.0, 0.0, 0.0, 1.0],
        ])
    }

    pub(crate) fn mul(&self, rhs: &Self) -> Option<Self> {
        let mut rows = [[0.0_f64; 4]; 4];
        for (r, out_row) in rows.iter_mut().enumerate() {
            for (c, cell) in out_row.iter_mut().enumerate() {
                let mut sum = 0.0_f64;
                for k in 0..4 {
                    sum += self.rows[r][k] * rhs.rows[k][c];
                }
                if !sum.is_finite() {
                    return None;
                }
                *cell = sum;
            }
        }
        Some(Self { rows })
    }

    pub(crate) fn is_identity(&self) -> bool {
        for r in 0..4 {
            for c in 0..4 {
                let expected = if r == c { 1.0 } else { 0.0 };
                if (self.rows[r][c] - expected).abs() > FRAME_ORTHO_TOL {
                    return false;
                }
            }
        }
        true
    }

    /// Determinant of the upper-left 3x3 linear submatrix.
    pub(crate) fn det3(&self) -> f64 {
        let m = &self.rows;
        m[0][0] * (m[1][1] * m[2][2] - m[1][2] * m[2][1])
            - m[0][1] * (m[1][0] * m[2][2] - m[1][2] * m[2][0])
            + m[0][2] * (m[1][0] * m[2][1] - m[1][1] * m[2][0])
    }

    pub(crate) fn transform_point(&self, point: [f64; 3]) -> Option<Point3> {
        let rows = &self.rows;
        let weight =
            rows[3][0] * point[0] + rows[3][1] * point[1] + rows[3][2] * point[2] + rows[3][3];
        if !weight.is_finite() || weight.abs() <= MIN_AXIS_NORM {
            return None;
        }
        let px =
            (rows[0][0] * point[0] + rows[0][1] * point[1] + rows[0][2] * point[2] + rows[0][3])
                / weight;
        let py =
            (rows[1][0] * point[0] + rows[1][1] * point[1] + rows[1][2] * point[2] + rows[1][3])
                / weight;
        let pz =
            (rows[2][0] * point[0] + rows[2][1] * point[1] + rows[2][2] * point[2] + rows[2][3])
                / weight;
        if px.is_finite() && py.is_finite() && pz.is_finite() {
            Some(Point3::new(px, py, pz))
        } else {
            None
        }
    }

    /// Converts a rigid right-handed affine transform into a CADIR frame
    /// construction. Returns `None` for non-rigid transforms (scaling, shear,
    /// mirroring, or projective bottom row).
    pub(crate) fn rigid_frame(&self) -> Option<Construction<kinds::Frame>> {
        let m = &self.rows;
        if m[3][0].abs() > FRAME_ORTHO_TOL
            || m[3][1].abs() > FRAME_ORTHO_TOL
            || m[3][2].abs() > FRAME_ORTHO_TOL
            || (m[3][3] - 1.0).abs() > FRAME_ORTHO_TOL
        {
            return None;
        }
        let cx = Vector3::new(m[0][0], m[1][0], m[2][0]);
        let cy = Vector3::new(m[0][1], m[1][1], m[2][1]);
        let cz = Vector3::new(m[0][2], m[1][2], m[2][2]);

        if (cx.norm() - 1.0).abs() > FRAME_ORTHO_TOL
            || (cy.norm() - 1.0).abs() > FRAME_ORTHO_TOL
            || (cz.norm() - 1.0).abs() > FRAME_ORTHO_TOL
            || cx.dot(cy).abs() > FRAME_ORTHO_TOL
            || cy.dot(cz).abs() > FRAME_ORTHO_TOL
            || cz.dot(cx).abs() > FRAME_ORTHO_TOL
            || (self.det3() - 1.0).abs() > FRAME_ORTHO_TOL
        {
            return None;
        }

        let origin = FinitePoint3::new(Point3::new(m[0][3], m[1][3], m[2][3]))?;
        let x_axis = UnitVector3::normalized(cx)?;
        let y_axis = UnitVector3::normalized(cy)?;
        let z_axis = UnitVector3::normalized(cz)?;
        let frame = FrameValue {
            origin,
            x_axis,
            y_axis,
            z_axis,
        };
        Some(Construction::new(Vec::new(), Some(frame)))
    }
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

    use super::{EvalEnv, Mat4, Value};
    use crate::ast::{BinaryOp, CallArg, Expr};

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
}
