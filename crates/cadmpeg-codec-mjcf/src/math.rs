// SPDX-License-Identifier: Apache-2.0
//! Orientation, frame, and symmetric 3x3 inertia math for MJCF parsing.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use cadmpeg_ir::math::portable::Portable;

/// Minimum vector/quaternion norm accepted as non-degenerate.
const ZERO_NORM_TOL: f64 = 1e-12;
/// Tolerance for detecting collinear or antiparallel unit vectors via dot product.
const ALIGNMENT_DOT_TOL: f64 = 1e-12;
/// Minimum `fromto` segment length (metres) accepted as non-degenerate.
const MIN_FROMTO_LEN: f64 = 1e-12;

/// A rigid pose in MJCF coordinates: translation in metres and unit quaternion
/// `[w, x, y, z]`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Pose {
    pub(crate) pos: [f64; 3],
    pub(crate) quat: [f64; 4],
}

impl Default for Pose {
    fn default() -> Self {
        Self {
            pos: [0.0; 3],
            quat: [1.0, 0.0, 0.0, 0.0],
        }
    }
}

impl Pose {
    /// Compose `self` followed by `inner` (`self * inner`).
    pub(crate) fn then(&self, inner: &Self) -> Self {
        Self {
            pos: vec_add(self.pos, quat_rotate(self.quat, inner.pos)),
            quat: quat_normalize(quat_mul(self.quat, inner.quat)).unwrap_or([1.0, 0.0, 0.0, 0.0]),
        }
    }

    /// Return the inverse rigid pose (`self^-1`).
    pub(crate) fn inverse(&self) -> Self {
        let q_inv = quat_conjugate(self.quat);
        let neg = quat_rotate(q_inv, self.pos).map(|v| -v);
        Self {
            pos: neg,
            quat: q_inv,
        }
    }
}

pub(crate) fn vec_add(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}

pub(crate) fn vec_sub(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

pub(crate) fn vec_scale(a: [f64; 3], s: f64) -> [f64; 3] {
    [a[0] * s, a[1] * s, a[2] * s]
}

pub(crate) fn vec_dot(a: [f64; 3], b: [f64; 3]) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

pub(crate) fn vec_cross(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

pub(crate) fn vec_norm(a: [f64; 3]) -> f64 {
    vec_dot(a, a).sqrt()
}

pub(crate) fn vec_normalize(a: [f64; 3]) -> Option<[f64; 3]> {
    let n = vec_norm(a);
    if !n.is_finite() || n <= ZERO_NORM_TOL {
        return None;
    }
    Some([a[0] / n, a[1] / n, a[2] / n])
}

pub(crate) fn quat_conjugate([w, x, y, z]: [f64; 4]) -> [f64; 4] {
    [w, -x, -y, -z]
}

pub(crate) fn quat_normalize([qw, qx, qy, qz]: [f64; 4]) -> Option<[f64; 4]> {
    let norm = (qw * qw + qx * qx + qy * qy + qz * qz).sqrt();
    if !norm.is_finite() || norm <= ZERO_NORM_TOL {
        return None;
    }
    let sign = if qw < 0.0 { -1.0 } else { 1.0 };
    Some([
        (qw / norm) * sign,
        (qx / norm) * sign,
        (qy / norm) * sign,
        (qz / norm) * sign,
    ])
}

pub(crate) fn quat_mul(a: [f64; 4], b: [f64; 4]) -> [f64; 4] {
    let [aw, ax, ay, az] = a;
    let [bw, bx, by, bz] = b;
    [
        aw * bw - ax * bx - ay * by - az * bz,
        aw * bx + ax * bw + ay * bz - az * by,
        aw * by - ax * bz + ay * bw + az * bx,
        aw * bz + ax * by - ay * bx + az * bw,
    ]
}

pub(crate) fn quat_rotate(quat: [f64; 4], vec: [f64; 3]) -> [f64; 3] {
    let [qw, qx, qy, qz] = quat;
    let imag = [qx, qy, qz];
    let twice_cross = vec_scale(vec_cross(imag, vec), 2.0);
    vec_add(
        vec_add(vec, vec_scale(twice_cross, qw)),
        vec_cross(imag, twice_cross),
    )
}

pub(crate) fn quat_from_axis_angle(axis: [f64; 3], angle_rad: f64) -> Option<[f64; 4]> {
    let u = vec_normalize(axis)?;
    if !angle_rad.is_finite() {
        return None;
    }
    let (s, c) = (angle_rad * 0.5).portable_sin_cos();
    quat_normalize([c, u[0] * s, u[1] * s, u[2] * s])
}

/// Convert Euler angles (already in radians) according to `MuJoCo` `eulerseq`:
/// lowercase letters denote intrinsic (body-fixed) rotations `R = R0 * R1 * R2`;
/// uppercase letters denote extrinsic (space-fixed) rotations `R = R2 * R1 * R0`.
pub(crate) fn quat_from_euler(angles_rad: [f64; 3], seq: &str) -> Option<[f64; 4]> {
    let mut chars = seq.chars();
    let c0 = chars.next()?;
    let c1 = chars.next()?;
    let c2 = chars.next()?;
    if chars.next().is_some() {
        return None;
    }
    let is_lower = c0.is_ascii_lowercase() && c1.is_ascii_lowercase() && c2.is_ascii_lowercase();
    let is_upper = c0.is_ascii_uppercase() && c1.is_ascii_uppercase() && c2.is_ascii_uppercase();
    if !is_lower && !is_upper {
        return None;
    }
    let axis_of = |c: char| -> Option<[f64; 3]> {
        match c.to_ascii_lowercase() {
            'x' => Some([1.0, 0.0, 0.0]),
            'y' => Some([0.0, 1.0, 0.0]),
            'z' => Some([0.0, 0.0, 1.0]),
            _ => None,
        }
    };
    let q0 = quat_from_axis_angle(axis_of(c0)?, angles_rad[0])?;
    let q1 = quat_from_axis_angle(axis_of(c1)?, angles_rad[1])?;
    let q2 = quat_from_axis_angle(axis_of(c2)?, angles_rad[2])?;
    let out = if is_lower {
        quat_mul(quat_mul(q0, q1), q2)
    } else {
        quat_mul(quat_mul(q2, q1), q0)
    };
    quat_normalize(out)
}

/// Convert a 3x3 proper rotation matrix (columns `[x, y, z]`) to a unit
/// quaternion `[w, x, y, z]`.
pub(crate) fn quat_from_mat3(cols: [[f64; 3]; 3]) -> Option<[f64; 4]> {
    let m00 = cols[0][0];
    let m10 = cols[0][1];
    let m20 = cols[0][2];
    let m01 = cols[1][0];
    let m11 = cols[1][1];
    let m21 = cols[1][2];
    let m02 = cols[2][0];
    let m12 = cols[2][1];
    let m22 = cols[2][2];

    let trace = m00 + m11 + m22;
    let q = if trace > 0.0 {
        let s = (trace + 1.0).sqrt() * 2.0;
        [0.25 * s, (m21 - m12) / s, (m02 - m20) / s, (m10 - m01) / s]
    } else if m00 > m11 && m00 > m22 {
        let s = (1.0 + m00 - m11 - m22).sqrt() * 2.0;
        [(m21 - m12) / s, 0.25 * s, (m01 + m10) / s, (m02 + m20) / s]
    } else if m11 > m22 {
        let s = (1.0 + m11 - m00 - m22).sqrt() * 2.0;
        [(m02 - m20) / s, (m01 + m10) / s, 0.25 * s, (m12 + m21) / s]
    } else {
        let s = (1.0 + m22 - m00 - m11).sqrt() * 2.0;
        [(m10 - m01) / s, (m02 + m20) / s, (m12 + m21) / s, 0.25 * s]
    };
    quat_normalize(q)
}

/// Convert a unit quaternion `[w, x, y, z]` to a 3x3 rotation matrix stored as
/// rows `[[r00, r01, r02], [r10, r11, r12], [r20, r21, r22]]`.
pub(crate) fn mat3_rows_from_quat([w, x, y, z]: [f64; 4]) -> [[f64; 3]; 3] {
    [
        [
            1.0 - 2.0 * (y * y + z * z),
            2.0 * (x * y - w * z),
            2.0 * (x * z + w * y),
        ],
        [
            2.0 * (x * y + w * z),
            1.0 - 2.0 * (x * x + z * z),
            2.0 * (y * z - w * x),
        ],
        [
            2.0 * (x * z - w * y),
            2.0 * (y * z + w * x),
            1.0 - 2.0 * (x * x + y * y),
        ],
    ]
}

/// Build an orthonormal rotation quaternion from `MuJoCo` `xyaxes="x1 x2 x3 y1 y2 y3"`.
pub(crate) fn quat_from_xyaxes(v: [f64; 6]) -> Option<[f64; 4]> {
    let x = vec_normalize([v[0], v[1], v[2]])?;
    let y_raw = [v[3], v[4], v[5]];
    let proj = vec_dot(y_raw, x);
    let y_orth = vec_sub(y_raw, vec_scale(x, proj));
    let y = vec_normalize(y_orth)?;
    let z = vec_normalize(vec_cross(x, y))?;
    quat_from_mat3([x, y, z])
}

/// Build a rotation quaternion aligning local `+Z` with the given non-zero axis.
pub(crate) fn quat_from_zaxis(axis: [f64; 3]) -> Option<[f64; 4]> {
    let z = vec_normalize(axis)?;
    let up = [0.0, 0.0, 1.0];
    let dot = vec_dot(up, z).clamp(-1.0, 1.0);
    if dot > 1.0 - ALIGNMENT_DOT_TOL {
        return Some([1.0, 0.0, 0.0, 0.0]);
    }
    if dot < -1.0 + ALIGNMENT_DOT_TOL {
        return Some([0.0, 1.0, 0.0, 0.0]);
    }
    let cross = vec_cross(up, z);
    quat_normalize([1.0 + dot, cross[0], cross[1], cross[2]])
}

/// Derive midpoint, segment length, and orientation quaternion (local `+Z` from
/// `p1` to `p2`) from `MuJoCo` `fromto="x1 y1 z1 x2 y2 z2"`.
pub(crate) fn from_to_frame(ft: [f64; 6]) -> Option<([f64; 3], f64, [f64; 4])> {
    let p1 = [ft[0], ft[1], ft[2]];
    let p2 = [ft[3], ft[4], ft[5]];
    let delta = vec_sub(p2, p1);
    let length = vec_norm(delta);
    if !length.is_finite() || length <= MIN_FROMTO_LEN {
        return None;
    }
    let center = vec_scale(vec_add(p1, p2), 0.5);
    let quat = quat_from_zaxis(delta)?;
    Some((center, length, quat))
}

/// Compute principal moments and principal-axes unit quaternion for a symmetric
/// 3x3 inertia tensor given in `MuJoCo` `fullinertia` order:
/// `[ixx, iyy, izz, ixy, ixz, iyz]`.
pub(crate) fn eigen_fullinertia(full: [f64; 6]) -> Option<([f64; 3], [f64; 4])> {
    let [ixx, iyy, izz, ixy, ixz, iyz] = full;
    if !full.iter().all(|v| v.is_finite()) {
        return None;
    }
    let mut mat = [[ixx, ixy, ixz], [ixy, iyy, iyz], [ixz, iyz, izz]];
    let mut vecs = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];

    // Bounded cyclic Jacobi rotations for a 3x3 symmetric matrix.
    for _ in 0..32 {
        let off_01 = mat[0][1].abs();
        let off_02 = mat[0][2].abs();
        let off_12 = mat[1][2].abs();
        let max_off = off_01.max(off_02).max(off_12);
        let diag_scale = mat[0][0]
            .abs()
            .max(mat[1][1].abs())
            .max(mat[2][2].abs())
            .max(1.0);
        if max_off <= 1e-15 * diag_scale {
            break;
        }
        let (row_p, row_q) = if off_01 >= off_02 && off_01 >= off_12 {
            (0, 1)
        } else if off_02 >= off_12 {
            (0, 2)
        } else {
            (1, 2)
        };
        let app = mat[row_p][row_p];
        let aqq = mat[row_q][row_q];
        let apq = mat[row_p][row_q];
        if apq.abs() <= 1e-30 {
            continue;
        }
        let tau = (aqq - app) / (2.0 * apq);
        let step = if tau >= 0.0 {
            1.0 / (tau + (1.0 + tau * tau).sqrt())
        } else {
            -1.0 / (-tau + (1.0 + tau * tau).sqrt())
        };
        let cos_a = 1.0 / (1.0 + step * step).sqrt();
        let sin_a = step * cos_a;

        mat[row_p][row_p] = app - step * apq;
        mat[row_q][row_q] = aqq + step * apq;
        mat[row_p][row_q] = 0.0;
        mat[row_q][row_p] = 0.0;

        for idx in 0..3 {
            if idx != row_p && idx != row_q {
                let arp = mat[idx][row_p];
                let arq = mat[idx][row_q];
                mat[idx][row_p] = cos_a * arp - sin_a * arq;
                mat[row_p][idx] = mat[idx][row_p];
                mat[idx][row_q] = sin_a * arp + cos_a * arq;
                mat[row_q][idx] = mat[idx][row_q];
            }
            let vrp = vecs[idx][row_p];
            let vrq = vecs[idx][row_q];
            vecs[idx][row_p] = cos_a * vrp - sin_a * vrq;
            vecs[idx][row_q] = sin_a * vrp + cos_a * vrq;
        }
    }

    let c0 = vec_normalize([vecs[0][0], vecs[1][0], vecs[2][0]])?;
    let mut c1 = vec_normalize([vecs[0][1], vecs[1][1], vecs[2][1]])?;
    let c2 = vec_normalize(vec_cross(c0, c1))?;
    // Ensure a strictly right-handed frame.
    let raw_c2 = [vecs[0][2], vecs[1][2], vecs[2][2]];
    let c2 = if vec_dot(c2, raw_c2) < 0.0 {
        c1 = vec_scale(c1, -1.0);
        vec_scale(c2, -1.0)
    } else {
        c2
    };
    let quat = quat_from_mat3([c0, c1, c2])?;
    let moments = [mat[0][0].max(0.0), mat[1][1].max(0.0), mat[2][2].max(0.0)];
    Some((moments, quat))
}
