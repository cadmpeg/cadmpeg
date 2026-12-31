// SPDX-License-Identifier: Apache-2.0
//! Pure 3D affine matrix and FBX Euler rotation helpers.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

pub(crate) fn trans4(t: [f64; 3]) -> [[f64; 4]; 3] {
    [
        [1.0, 0.0, 0.0, t[0]],
        [0.0, 1.0, 0.0, t[1]],
        [0.0, 0.0, 1.0, t[2]],
    ]
}

pub(crate) fn rot4(r: &[[f64; 3]; 3]) -> [[f64; 4]; 3] {
    [
        [r[0][0], r[0][1], r[0][2], 0.0],
        [r[1][0], r[1][1], r[1][2], 0.0],
        [r[2][0], r[2][1], r[2][2], 0.0],
    ]
}

pub(crate) fn scale4(s: [f64; 3]) -> [[f64; 4]; 3] {
    [
        [s[0], 0.0, 0.0, 0.0],
        [0.0, s[1], 0.0, 0.0],
        [0.0, 0.0, s[2], 0.0],
    ]
}

pub(crate) fn mul4(a: &[[f64; 4]; 3], b: &[[f64; 4]; 3]) -> [[f64; 4]; 3] {
    let mut out = [[0.0_f64; 4]; 3];
    for r in 0..3 {
        for c in 0..3 {
            out[r][c] = a[r][0] * b[0][c] + a[r][1] * b[1][c] + a[r][2] * b[2][c];
        }
        out[r][3] = a[r][0] * b[0][3] + a[r][1] * b[1][3] + a[r][2] * b[2][3] + a[r][3];
    }
    out
}

pub(crate) fn inverse3(m: &[[f64; 3]; 3]) -> Option<[[f64; 3]; 3]> {
    let c00 = m[1][1] * m[2][2] - m[1][2] * m[2][1];
    let c01 = m[1][2] * m[2][0] - m[1][0] * m[2][2];
    let c02 = m[1][0] * m[2][1] - m[1][1] * m[2][0];
    let det = m[0][0] * c00 + m[0][1] * c01 + m[0][2] * c02;
    if !det.is_finite() || det.abs() <= 1e-24 {
        return None;
    }
    let inv_det = 1.0 / det;
    Some([
        [
            c00 * inv_det,
            (m[0][2] * m[2][1] - m[0][1] * m[2][2]) * inv_det,
            (m[0][1] * m[1][2] - m[0][2] * m[1][1]) * inv_det,
        ],
        [
            c01 * inv_det,
            (m[0][0] * m[2][2] - m[0][2] * m[2][0]) * inv_det,
            (m[0][2] * m[1][0] - m[0][0] * m[1][2]) * inv_det,
        ],
        [
            c02 * inv_det,
            (m[0][1] * m[2][0] - m[0][0] * m[2][1]) * inv_det,
            (m[0][0] * m[1][1] - m[0][1] * m[1][0]) * inv_det,
        ],
    ])
}

fn rot_x(deg: f64) -> [[f64; 3]; 3] {
    let (s, c) = deg.to_radians().sin_cos();
    [[1.0, 0.0, 0.0], [0.0, c, -s], [0.0, s, c]]
}

fn rot_y(deg: f64) -> [[f64; 3]; 3] {
    let (s, c) = deg.to_radians().sin_cos();
    [[c, 0.0, s], [0.0, 1.0, 0.0], [-s, 0.0, c]]
}

fn rot_z(deg: f64) -> [[f64; 3]; 3] {
    let (s, c) = deg.to_radians().sin_cos();
    [[c, -s, 0.0], [s, c, 0.0], [0.0, 0.0, 1.0]]
}

pub(crate) fn mul3(a: &[[f64; 3]; 3], b: &[[f64; 3]; 3]) -> [[f64; 3]; 3] {
    let mut out = [[0.0_f64; 3]; 3];
    for r in 0..3 {
        for c in 0..3 {
            out[r][c] = a[r][0] * b[0][c] + a[r][1] * b[1][c] + a[r][2] * b[2][c];
        }
    }
    out
}

pub(crate) fn transpose3(m: &[[f64; 3]; 3]) -> [[f64; 3]; 3] {
    [
        [m[0][0], m[1][0], m[2][0]],
        [m[0][1], m[1][1], m[2][1]],
        [m[0][2], m[1][2], m[2][2]],
    ]
}

pub(crate) fn euler_matrix_xyz_deg(deg: [f64; 3]) -> [[f64; 3]; 3] {
    let rx = rot_x(deg[0]);
    let ry = rot_y(deg[1]);
    let rz = rot_z(deg[2]);
    mul3(&rz, &mul3(&ry, &rx))
}

/// Evaluates FBX Euler rotation order `0..=5` (`XYZ`, `XZY`, `YZX`, `YXZ`, `ZXY`, `ZYX`).
/// Returns `(matrix, supported)`.
pub(crate) fn euler_matrix_deg(deg: [f64; 3], order: i32) -> ([[f64; 3]; 3], bool) {
    let rx = rot_x(deg[0]);
    let ry = rot_y(deg[1]);
    let rz = rot_z(deg[2]);
    match order {
        0 => (mul3(&rz, &mul3(&ry, &rx)), true), // EulerXYZ
        1 => (mul3(&ry, &mul3(&rz, &rx)), true), // EulerXZY
        2 => (mul3(&rx, &mul3(&rz, &ry)), true), // EulerYZX
        3 => (mul3(&rz, &mul3(&rx, &ry)), true), // EulerYXZ
        4 => (mul3(&ry, &mul3(&rx, &rz)), true), // EulerZXY
        5 => (mul3(&rx, &mul3(&ry, &rz)), true), // EulerZYX
        _ => (mul3(&rz, &mul3(&ry, &rx)), false),
    }
}
