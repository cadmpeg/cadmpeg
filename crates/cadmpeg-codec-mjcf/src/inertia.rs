// SPDX-License-Identifier: Apache-2.0
//! Analytic `inertiafromgeom` mass, center-of-mass, and symmetric 3x3 inertia
//! tensor derivation for `MuJoCo` bodies.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::BTreeMap;
use std::f64::consts::PI;

use crate::math::{self, Pose};
use crate::parse::{InertiaFromGeom, MjcfBody, MjcfGeom, MjcfGeomShape, MjcfInertial, MjcfMesh};

/// `MuJoCo` default geom density (kg/m^3).
pub(crate) const DEFAULT_GEOM_DENSITY: f64 = 1_000.0;
/// Minimum positive mass (kg) considered non-degenerate.
const MIN_MASS_TOL: f64 = 1e-18;
/// Minimum enclosed volume (m^3) considered non-degenerate for density-based mass.
const MIN_VOLUME_TOL: f64 = 1e-21;

/// Outcome of deriving a body's inertial properties from its geoms.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum InertiaOutcome {
    /// Use the explicit `<inertial>` element without synthesizing from geoms.
    Explicit(MjcfInertial),
    /// Synthesized from geoms (via `auto` or `true`).
    Derived(MjcfInertial),
    /// No `<inertial>` was used and no candidate geom produced inertia.
    None,
    /// Candidate geoms inside `inertiagrouprange` could not produce mass/inertia
    /// (for example, only `plane` or unresolvable external `mesh` geoms).
    Failed,
}

#[derive(Debug, Clone, Copy)]
struct GeomContribution {
    mass: f64,
    /// Center of mass in the owning body's local frame (metres).
    com_body: [f64; 3],
    /// Symmetric 3x3 inertia tensor about `com_body`, expressed in body frame (kg*m^2).
    inertia_body: [[f64; 3]; 3],
}

/// Resolve the effective inertial record for `body` under `<compiler>` settings.
pub(crate) fn resolve_body_inertial(
    body: &MjcfBody,
    mode: InertiaFromGeom,
    group_range: [u8; 2],
    meshes: &BTreeMap<String, MjcfMesh>,
) -> InertiaOutcome {
    match mode {
        InertiaFromGeom::False => match body.inertial {
            Some(i) => InertiaOutcome::Explicit(i),
            None => InertiaOutcome::None,
        },
        InertiaFromGeom::Auto => match body.inertial {
            Some(i) => InertiaOutcome::Explicit(i),
            None => compute_from_geoms(&body.geoms, group_range, meshes),
        },
        InertiaFromGeom::True => compute_from_geoms(&body.geoms, group_range, meshes),
    }
}

/// Compute composite mass, center of mass, and principal inertia tensor in the
/// body frame from all geoms within `group_range`.
pub(crate) fn compute_from_geoms(
    geoms: &[MjcfGeom],
    group_range: [u8; 2],
    meshes: &BTreeMap<String, MjcfMesh>,
) -> InertiaOutcome {
    let mut contributions = Vec::new();
    let mut saw_uncomputable = false;

    for geom in geoms {
        if geom.group < group_range[0] || geom.group > group_range[1] {
            continue;
        }
        // Explicit zero mass contributes nothing and is not an error.
        if geom.mass.is_some_and(|m| m <= 0.0) {
            continue;
        }
        if geom.mass.is_none() && geom.density.is_some_and(|d| d <= 0.0) {
            continue;
        }
        match geom_contribution(geom, meshes) {
            Some(contrib) => contributions.push(contrib),
            None => saw_uncomputable = true,
        }
    }

    let total_mass: f64 = contributions.iter().map(|c| c.mass).sum();
    if !total_mass.is_finite() || total_mass <= MIN_MASS_TOL {
        return if saw_uncomputable {
            InertiaOutcome::Failed
        } else {
            InertiaOutcome::None
        };
    }

    let mut weighted_com = [0.0; 3];
    for c in &contributions {
        weighted_com = math::vec_add(weighted_com, math::vec_scale(c.com_body, c.mass));
    }
    let com = math::vec_scale(weighted_com, 1.0 / total_mass);

    // Accumulate body-frame inertia about composite COM using Steiner's parallel-axis theorem.
    let mut tensor = [[0.0; 3]; 3];
    for c in &contributions {
        let d = math::vec_sub(c.com_body, com);
        let d_sq = math::vec_dot(d, d);
        for row in 0..3 {
            for col in 0..3 {
                let delta = if row == col { 1.0 } else { 0.0 };
                let steiner = c.mass * (delta * d_sq - d[row] * d[col]);
                tensor[row][col] += c.inertia_body[row][col] + steiner;
            }
        }
    }

    let full = [
        tensor[0][0],
        tensor[1][1],
        tensor[2][2],
        0.5 * (tensor[0][1] + tensor[1][0]),
        0.5 * (tensor[0][2] + tensor[2][0]),
        0.5 * (tensor[1][2] + tensor[2][1]),
    ];

    let Some((moments, quat)) = math::eigen_fullinertia(full) else {
        return InertiaOutcome::Failed;
    };

    InertiaOutcome::Derived(MjcfInertial {
        center: Pose { pos: com, quat },
        mass: total_mass,
        moments,
    })
}

fn geom_contribution(
    geom: &MjcfGeom,
    meshes: &BTreeMap<String, MjcfMesh>,
) -> Option<GeomContribution> {
    let density_fallback = geom.density.unwrap_or(DEFAULT_GEOM_DENSITY);

    let (mass, com_local, inertia_local) = match &geom.shape {
        MjcfGeomShape::Box {
            half_extents: [hx, hy, hz],
        } => {
            let vol = 8.0 * hx * hy * hz;
            let mass = resolve_mass(geom.mass, density_fallback, vol)?;
            let ixx = mass * (hy * hy + hz * hz) / 3.0;
            let iyy = mass * (hx * hx + hz * hz) / 3.0;
            let izz = mass * (hx * hx + hy * hy) / 3.0;
            (
                mass,
                [0.0; 3],
                [[ixx, 0.0, 0.0], [0.0, iyy, 0.0], [0.0, 0.0, izz]],
            )
        }
        MjcfGeomShape::Sphere { radius: r } => {
            let vol = (4.0 / 3.0) * PI * r * r * r;
            let mass = resolve_mass(geom.mass, density_fallback, vol)?;
            let i = 0.4 * mass * r * r;
            (
                mass,
                [0.0; 3],
                [[i, 0.0, 0.0], [0.0, i, 0.0], [0.0, 0.0, i]],
            )
        }
        MjcfGeomShape::Cylinder {
            radius: r,
            half_length: h,
        } => {
            let vol = 2.0 * PI * r * r * h;
            let mass = resolve_mass(geom.mass, density_fallback, vol)?;
            let i_trans = mass * (3.0 * r * r + 4.0 * h * h) / 12.0;
            let i_axis = 0.5 * mass * r * r;
            (
                mass,
                [0.0; 3],
                [[i_trans, 0.0, 0.0], [0.0, i_trans, 0.0], [0.0, 0.0, i_axis]],
            )
        }
        MjcfGeomShape::Capsule {
            radius: r,
            half_length: h,
        } => {
            // Exact cylinder + two hemispherical end-caps via Steiner parallel-axis theorem.
            let r2 = r * r;
            let h2 = h * h;
            let vol_cyl = 2.0 * PI * r2 * h;
            let vol_sph = (4.0 / 3.0) * PI * r2 * r;
            let vol = vol_cyl + vol_sph;
            let mass = resolve_mass(geom.mass, density_fallback, vol)?;
            let m_cyl = mass * (vol_cyl / vol);
            let m_sph = mass * (vol_sph / vol);
            let i_trans =
                m_cyl * (3.0 * r2 + 4.0 * h2) / 12.0 + m_sph * (0.4 * r2 + h2 + 0.75 * h * r);
            let i_axis = 0.5 * m_cyl * r2 + 0.4 * m_sph * r2;
            (
                mass,
                [0.0; 3],
                [[i_trans, 0.0, 0.0], [0.0, i_trans, 0.0], [0.0, 0.0, i_axis]],
            )
        }
        MjcfGeomShape::Ellipsoid {
            radii: [rx, ry, rz],
        } => {
            let vol = (4.0 / 3.0) * PI * rx * ry * rz;
            let mass = resolve_mass(geom.mass, density_fallback, vol)?;
            let ixx = 0.2 * mass * (ry * ry + rz * rz);
            let iyy = 0.2 * mass * (rx * rx + rz * rz);
            let izz = 0.2 * mass * (rx * rx + ry * ry);
            (
                mass,
                [0.0; 3],
                [[ixx, 0.0, 0.0], [0.0, iyy, 0.0], [0.0, 0.0, izz]],
            )
        }
        MjcfGeomShape::Mesh { name } => {
            let mesh = meshes.get(name)?;
            mesh_mass_properties(mesh, geom.mass, density_fallback)?
        }
        MjcfGeomShape::Plane { .. } => return None,
    };

    if !mass.is_finite() || mass <= MIN_MASS_TOL {
        return None;
    }

    let rot = math::mat3_rows_from_quat(geom.pose.quat);
    let com_body = math::vec_add(geom.pose.pos, math::quat_rotate(geom.pose.quat, com_local));
    let inertia_body = rotate_tensor(rot, inertia_local);

    Some(GeomContribution {
        mass,
        com_body,
        inertia_body,
    })
}

fn resolve_mass(explicit_mass: Option<f64>, density: f64, volume: f64) -> Option<f64> {
    if !volume.is_finite() || volume <= MIN_VOLUME_TOL {
        return None;
    }
    let m = match explicit_mass {
        Some(m) => m,
        None => density * volume,
    };
    (m.is_finite() && m > MIN_MASS_TOL).then_some(m)
}

/// Exact signed-tetrahedron volume, center of mass, and covariance inertia
/// tensor for a closed triangle mesh in local coordinates.
fn mesh_mass_properties(
    mesh: &MjcfMesh,
    explicit_mass: Option<f64>,
    density: f64,
) -> Option<(f64, [f64; 3], [[f64; 3]; 3])> {
    if mesh.vertices.is_empty() || mesh.faces.is_empty() {
        return None;
    }

    let mut signed_vol = 0.0;
    let mut com_num = [0.0; 3];
    let mut cov = [[0.0; 3]; 3];

    for &[i0, i1, i2] in &mesh.faces {
        let v0 = *mesh.vertices.get(usize::try_from(i0).ok()?)?;
        let v1 = *mesh.vertices.get(usize::try_from(i1).ok()?)?;
        let v2 = *mesh.vertices.get(usize::try_from(i2).ok()?)?;

        let det = math::vec_dot(v0, math::vec_cross(v1, v2));
        let v_tet = det / 6.0;
        signed_vol += v_tet;

        let sum = math::vec_add(math::vec_add(v0, v1), v2);
        com_num = math::vec_add(com_num, math::vec_scale(sum, v_tet * 0.25));

        let scale = det / 120.0;
        for row in 0..3 {
            for col in 0..3 {
                let term = 2.0 * (v0[row] * v0[col] + v1[row] * v1[col] + v2[row] * v2[col])
                    + v0[row] * v1[col]
                    + v1[row] * v0[col]
                    + v0[row] * v2[col]
                    + v2[row] * v0[col]
                    + v1[row] * v2[col]
                    + v2[row] * v1[col];
                cov[row][col] += scale * term;
            }
        }
    }

    if !signed_vol.is_finite() || signed_vol.abs() <= MIN_VOLUME_TOL {
        return None;
    }

    // Handle consistently inward-wound closed meshes cleanly.
    let sign = if signed_vol < 0.0 { -1.0 } else { 1.0 };
    let vol = signed_vol * sign;
    let com = math::vec_scale(com_num, sign / vol);

    let mut cov_com = [[0.0; 3]; 3];
    for row in 0..3 {
        for col in 0..3 {
            cov_com[row][col] = cov[row][col] * sign - vol * com[row] * com[col];
        }
    }

    let mass = resolve_mass(explicit_mass, density, vol)?;
    let rho = mass / vol;

    let ixx = rho * (cov_com[1][1] + cov_com[2][2]);
    let iyy = rho * (cov_com[0][0] + cov_com[2][2]);
    let izz = rho * (cov_com[0][0] + cov_com[1][1]);
    let ixy = -rho * cov_com[0][1];
    let ixz = -rho * cov_com[0][2];
    let iyz = -rho * cov_com[1][2];

    let tensor = [[ixx, ixy, ixz], [ixy, iyy, iyz], [ixz, iyz, izz]];
    if !tensor.iter().flatten().all(|v| v.is_finite()) {
        return None;
    }

    Some((mass, com, tensor))
}

/// Compute `R * I * R^T` for rotation matrix rows `R` and symmetric tensor `I`.
fn rotate_tensor(rot: [[f64; 3]; 3], tensor: [[f64; 3]; 3]) -> [[f64; 3]; 3] {
    let mut temp = [[0.0; 3]; 3];
    for row in 0..3 {
        for col in 0..3 {
            temp[row][col] = rot[row][0] * tensor[0][col]
                + rot[row][1] * tensor[1][col]
                + rot[row][2] * tensor[2][col];
        }
    }
    let mut out = [[0.0; 3]; 3];
    for row in 0..3 {
        for col in 0..3 {
            out[row][col] = temp[row][0] * rot[col][0]
                + temp[row][1] * rot[col][1]
                + temp[row][2] * rot[col][2];
        }
    }
    out
}
