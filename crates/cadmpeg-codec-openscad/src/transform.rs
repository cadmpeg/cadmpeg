// SPDX-License-Identifier: Apache-2.0
//! 2D and 4x4 affine transformation math and exact orthogonal frame/primitive
//! decomposition for `OpenSCAD`.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use cadmpeg_ir::design::construction::{kinds, Construction, FrameValue};
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::scalar::{FinitePoint3, UnitVector3};

/// Tolerance for checking orthonormality and determinant +1 of a rigid 4x4 frame.
const FRAME_ORTHO_TOL: f64 = 1e-6;

/// Relative tolerance for isotropic scale checks on spheres and cylinders.
const SCALE_ISO_TOL: f64 = 1e-6;

/// Minimum axis length accepted for `rotate(a, v)`, `mirror(v)`, or linear columns.
const MIN_AXIS_NORM: f64 = 1e-12;

/// Planar 2D affine transform extracted from the XY submatrix of a [`Mat4`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Mat2D {
    pub(crate) a: f64,
    pub(crate) b: f64,
    pub(crate) c: f64,
    pub(crate) d: f64,
    pub(crate) tx: f64,
    pub(crate) ty: f64,
}

impl Mat2D {
    pub(crate) fn apply(&self, p: [f64; 2]) -> Option<[f64; 2]> {
        let x = self.a * p[0] + self.b * p[1] + self.tx;
        let y = self.c * p[0] + self.d * p[1] + self.ty;
        (x.is_finite() && y.is_finite()).then_some([x, y])
    }

    pub(crate) fn det(&self) -> f64 {
        self.a * self.d - self.b * self.c
    }

    /// Returns the uniform isotropic scale factor if the linear 2x2 part is a
    /// scaled orthogonal matrix (rotation/reflection with uniform scale).
    pub(crate) fn isotropic_scale(&self) -> Option<f64> {
        let c0x = self.a;
        let c0y = self.c;
        let c1x = self.b;
        let c1y = self.d;
        let l0 = (c0x * c0x + c0y * c0y).sqrt();
        let l1 = (c1x * c1x + c1y * c1y).sqrt();
        if l0 <= MIN_AXIS_NORM || l1 <= MIN_AXIS_NORM {
            return None;
        }
        let dot = (c0x * c1x + c0y * c1y) / (l0 * l1);
        let max_l = l0.max(l1).max(1.0);
        if dot.abs() > FRAME_ORTHO_TOL || (l0 - l1).abs() > SCALE_ISO_TOL * max_l {
            return None;
        }
        Some((l0 + l1) * 0.5)
    }
}

/// Row-major 4x4 affine transformation matrix.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Mat4 {
    pub(crate) rows: [[f64; 4]; 4],
}

struct OrthogonalDecomp {
    axes: [Vector3; 3],
    scales: [f64; 3],
    det: f64,
    origin: [f64; 3],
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
        let unit = UnitVector3::normalized(Vector3::new(axis[0], axis[1], axis[2]))?;
        let rigid = cadmpeg_ir::transform::Turn::new(unit, angle_deg.to_radians())
            .transform(Point3::new(0.0, 0.0, 0.0))?;
        let [r0, r1, r2] = cadmpeg_ir::transform::Transform::from(rigid).affine_rows();
        Self::from_rows([r0, r1, r2, [0.0, 0.0, 0.0, 1.0]])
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

    fn is_affine(&self) -> bool {
        let m = &self.rows;
        m[3][0].abs() <= FRAME_ORTHO_TOL
            && m[3][1].abs() <= FRAME_ORTHO_TOL
            && m[3][2].abs() <= FRAME_ORTHO_TOL
            && (m[3][3] - 1.0).abs() <= FRAME_ORTHO_TOL
    }

    /// Extracts unit orthogonal column axes and column scale magnitudes if the
    /// upper-left 3x3 linear part has nonzero mutually orthogonal columns.
    fn orthogonal_decomposition(&self) -> Option<OrthogonalDecomp> {
        if !self.is_affine() {
            return None;
        }
        let m = &self.rows;
        let c0 = Vector3::new(m[0][0], m[1][0], m[2][0]);
        let c1 = Vector3::new(m[0][1], m[1][1], m[2][1]);
        let c2 = Vector3::new(m[0][2], m[1][2], m[2][2]);

        let l0 = c0.norm();
        let l1 = c1.norm();
        let l2 = c2.norm();
        if !l0.is_finite()
            || !l1.is_finite()
            || !l2.is_finite()
            || l0 <= MIN_AXIS_NORM
            || l1 <= MIN_AXIS_NORM
            || l2 <= MIN_AXIS_NORM
        {
            return None;
        }
        let u0 = Vector3::new(c0.x / l0, c0.y / l0, c0.z / l0);
        let u1 = Vector3::new(c1.x / l1, c1.y / l1, c1.z / l1);
        let u2 = Vector3::new(c2.x / l2, c2.y / l2, c2.z / l2);

        if u0.dot(u1).abs() > FRAME_ORTHO_TOL
            || u1.dot(u2).abs() > FRAME_ORTHO_TOL
            || u2.dot(u0).abs() > FRAME_ORTHO_TOL
        {
            return None;
        }
        let unit_det = u0.dot(u1.cross(u2));
        if (unit_det.abs() - 1.0).abs() > FRAME_ORTHO_TOL {
            return None;
        }
        let origin = [m[0][3], m[1][3], m[2][3]];
        Some(OrthogonalDecomp {
            axes: [u0, u1, u2],
            scales: [l0, l1, l2],
            det: unit_det,
            origin,
        })
    }

    /// Extracts a non-degenerate planar XY affine transform. Returns `None` if
    /// the matrix tilts out of the XY plane, translates in Z, or is singular.
    pub(crate) fn planar_xy_transform(&self) -> Option<Mat2D> {
        if !self.is_affine() {
            return None;
        }
        let m = &self.rows;
        if m[0][2].abs() > FRAME_ORTHO_TOL
            || m[1][2].abs() > FRAME_ORTHO_TOL
            || m[2][0].abs() > FRAME_ORTHO_TOL
            || m[2][1].abs() > FRAME_ORTHO_TOL
            || m[2][3].abs() > FRAME_ORTHO_TOL
        {
            return None;
        }
        let mat = Mat2D {
            a: m[0][0],
            b: m[0][1],
            c: m[1][0],
            d: m[1][1],
            tx: m[0][3],
            ty: m[1][3],
        };
        (mat.det().abs() > MIN_AXIS_NORM).then_some(mat)
    }

    /// Converts a rigid right-handed affine transform into a CADIR frame
    /// construction. Returns `None` for non-rigid transforms (scaling, shear,
    /// mirroring, or projective bottom row).
    pub(crate) fn rigid_frame(&self) -> Option<Construction<kinds::Frame>> {
        let OrthogonalDecomp {
            axes: [u0, u1, u2],
            scales: [l0, l1, l2],
            det,
            origin,
        } = self.orthogonal_decomposition()?;
        if (l0 - 1.0).abs() > FRAME_ORTHO_TOL
            || (l1 - 1.0).abs() > FRAME_ORTHO_TOL
            || (l2 - 1.0).abs() > FRAME_ORTHO_TOL
            || (det - 1.0).abs() > FRAME_ORTHO_TOL
        {
            return None;
        }
        make_frame(origin, u0, u1, u2)
    }

    /// Resolves an orthogonal affine transform (including anisotropic scale and
    /// reflection) applied to a box spanning `[0, sx] x [0, sy] x [0, sz]`.
    /// Returns `(placement_opt, [dim_x, dim_y, dim_z])` with a right-handed frame.
    pub(crate) fn resolve_box_transform(
        &self,
        size: [f64; 3],
    ) -> Option<(Option<Construction<kinds::Frame>>, [f64; 3])> {
        let OrthogonalDecomp {
            axes: [mut u0, mut u1, mut u2],
            scales: [l0, l1, l2],
            det,
            mut origin,
        } = self.orthogonal_decomposition()?;
        let dims = [size[0] * l0, size[1] * l1, size[2] * l2];
        if !dims.iter().all(|d| d.is_finite() && *d > 0.0) {
            return None;
        }
        if det < 0.0 {
            // Flip the most-negative diagonal axis and shift origin to its far corner
            // so the right-handed frame covers the exact same reflected box volume.
            let scores = [u0.x, u1.y, u2.z];
            let flip = if scores[1] < scores[0] && scores[1] <= scores[2] {
                1
            } else if scores[2] < scores[0] && scores[2] < scores[1] {
                2
            } else {
                0
            };
            match flip {
                0 => {
                    origin[0] += dims[0] * u0.x;
                    origin[1] += dims[0] * u0.y;
                    origin[2] += dims[0] * u0.z;
                    u0 = Vector3::new(-u0.x, -u0.y, -u0.z);
                }
                1 => {
                    origin[0] += dims[1] * u1.x;
                    origin[1] += dims[1] * u1.y;
                    origin[2] += dims[1] * u1.z;
                    u1 = Vector3::new(-u1.x, -u1.y, -u1.z);
                }
                _ => {
                    origin[0] += dims[2] * u2.x;
                    origin[1] += dims[2] * u2.y;
                    origin[2] += dims[2] * u2.z;
                    u2 = Vector3::new(-u2.x, -u2.y, -u2.z);
                }
            }
        }
        let frame = make_frame(origin, u0, u1, u2)?;
        let placement = if is_identity_frame(origin, u0, u1, u2) {
            None
        } else {
            Some(frame)
        };
        Some((placement, dims))
    }

    /// Resolves an orthogonal affine transform with isotropic XY radial scale
    /// (plus arbitrary axial Z scale and reflection) applied to a cylinder/cone
    /// along `+Z` from `0` to `h` with radii `(r1, r2)`.
    pub(crate) fn resolve_cylinder_transform(
        &self,
        h: f64,
        r1: f64,
        r2: f64,
    ) -> Option<(Option<Construction<kinds::Frame>>, f64, f64, f64)> {
        let OrthogonalDecomp {
            axes: [mut u0, u1, u2],
            scales: [l0, l1, l2],
            det,
            origin,
        } = self.orthogonal_decomposition()?;
        let max_r = l0.max(l1).max(1.0);
        if (l0 - l1).abs() > SCALE_ISO_TOL * max_r {
            return None;
        }
        let sr = (l0 + l1) * 0.5;
        let new_h = h * l2;
        let new_r1 = r1 * sr;
        let new_r2 = r2 * sr;
        if !new_h.is_finite() || new_h <= 0.0 || !new_r1.is_finite() || !new_r2.is_finite() {
            return None;
        }
        if det < 0.0 {
            // Radial symmetry lets us flip u0 without changing the swept solid or taper.
            u0 = Vector3::new(-u0.x, -u0.y, -u0.z);
        }
        let frame = make_frame(origin, u0, u1, u2)?;
        let placement = if is_identity_frame(origin, u0, u1, u2) {
            None
        } else {
            Some(frame)
        };
        Some((placement, new_h, new_r1, new_r2))
    }

    /// Resolves an orthogonal affine transform with uniform isotropic scale
    /// (plus arbitrary reflection) applied to a sphere centered at origin.
    pub(crate) fn resolve_sphere_transform(
        &self,
        r: f64,
    ) -> Option<(Option<Construction<kinds::Frame>>, f64)> {
        let OrthogonalDecomp {
            axes: [mut u0, u1, u2],
            scales: [l0, l1, l2],
            det,
            origin,
        } = self.orthogonal_decomposition()?;
        let max_l = l0.max(l1).max(l2).max(1.0);
        if (l0 - l1).abs() > SCALE_ISO_TOL * max_l
            || (l1 - l2).abs() > SCALE_ISO_TOL * max_l
            || (l2 - l0).abs() > SCALE_ISO_TOL * max_l
        {
            return None;
        }
        let scale = (l0 + l1 + l2) / 3.0;
        let new_r = r * scale;
        if !new_r.is_finite() || new_r <= 0.0 {
            return None;
        }
        if det < 0.0 {
            u0 = Vector3::new(-u0.x, -u0.y, -u0.z);
        }
        let frame = make_frame(origin, u0, u1, u2)?;
        let placement = if is_identity_frame(origin, u0, u1, u2) {
            None
        } else {
            Some(frame)
        };
        Some((placement, new_r))
    }
}

fn make_frame(
    origin: [f64; 3],
    u0: Vector3,
    u1: Vector3,
    u2: Vector3,
) -> Option<Construction<kinds::Frame>> {
    let origin = FinitePoint3::new(Point3::new(origin[0], origin[1], origin[2]))?;
    let x_axis = UnitVector3::normalized(u0)?;
    let y_axis = UnitVector3::normalized(u1)?;
    let z_axis = UnitVector3::normalized(u2)?;
    let frame = FrameValue {
        origin,
        x_axis,
        y_axis,
        z_axis,
    };
    Some(Construction::new(Vec::new(), Some(frame)))
}

fn is_identity_frame(origin: [f64; 3], u0: Vector3, u1: Vector3, u2: Vector3) -> bool {
    origin[0].abs() <= FRAME_ORTHO_TOL
        && origin[1].abs() <= FRAME_ORTHO_TOL
        && origin[2].abs() <= FRAME_ORTHO_TOL
        && (u0.x - 1.0).abs() <= FRAME_ORTHO_TOL
        && u0.y.abs() <= FRAME_ORTHO_TOL
        && u0.z.abs() <= FRAME_ORTHO_TOL
        && u1.x.abs() <= FRAME_ORTHO_TOL
        && (u1.y - 1.0).abs() <= FRAME_ORTHO_TOL
        && u1.z.abs() <= FRAME_ORTHO_TOL
        && u2.x.abs() <= FRAME_ORTHO_TOL
        && u2.y.abs() <= FRAME_ORTHO_TOL
        && (u2.z - 1.0).abs() <= FRAME_ORTHO_TOL
}
