// SPDX-License-Identifier: Apache-2.0
//! Shell and grid decoding into millimetres, with instance affines and
//! optional vertex normals.
//!
//! A shell carries vertices in metres, a face list of unsigned triangle strips
//! (8, 16, or 32 bits wide), and optional vertex normals. Strip triangle `i` is
//! `(s[i], s[i+1], s[i+2])` for even `i` and `(s[i+1], s[i], s[i+2])` for odd
//! `i`, which makes every triangle counter-clockwise seen from outside. A
//! shell instance applies an affine to the points and normals of a source
//! shell and reuses its strips unchanged. Lengths leave this module in
//! millimetres.

use cadmpeg_ir::unknown::part::Cause;

#[cfg(test)]
use super::mesh_decode::decode_grid;
use super::mesh_decode::{decode_faces, decode_normals, decode_points, transform_normal};
#[cfg(test)]
use super::mesh_types::Grid;
use super::mesh_types::{Faces, Points, Shell as DecodedShell};
use super::scene::{Object, Scene};
use super::walk::Shell;

/// Millimetres per metre.
pub(super) const MILLIMETRES_PER_METRE: f64 = 1000.0;
/// Deepest chain of shell instances followed to a source shell.
// resource-cap: MAX_INSTANCE_CHAIN = 4
const MAX_INSTANCE_CHAIN: usize = 8;

/// A point set with triangles and optional aligned vertex normals.
#[derive(Debug, Default)]
pub(super) struct MeshData {
    /// Positions in millimetres.
    pub(super) positions: Vec<[f64; 3]>,
    /// Counter-clockwise triangles.
    pub(super) triangles: Vec<[u32; 3]>,
    /// Unit vertex normals aligned with `positions` when every appended shell
    /// carries stored normals.
    pub(super) normals: Option<Vec<[f64; 3]>>,
}

/// Why a shell or grid could not be decoded.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum ShellError {
    /// The object id is not in the store.
    Missing,
    /// The object is not a shell and not an instance of one.
    NotShell,
    /// The point array length does not match the vertex count.
    Points,
    /// Quantized point encoding is not supported.
    #[cfg(test)]
    QuantizedPoints,
    /// The face list is malformed.
    FaceList,
    /// Connectivity-compressed face streams are not supported.
    #[cfg(test)]
    ConnectivityStream,
    /// A strip index lies outside the shell.
    Index,
    /// The normal array is malformed.
    Normals,
    /// The normal compression scheme or bit width is not supported.
    UnsupportedNormals,
    /// The grid dimensions are invalid.
    #[cfg(test)]
    Grid,
    /// The mesh would exceed the caps.
    TooLarge,
}

impl ShellError {
    /// Text for loss messages.
    pub(super) const fn text(self) -> &'static str {
        match self {
            Self::Missing => "object is missing from the store",
            Self::NotShell => "object is not a shell",
            Self::Points => "point array is malformed",
            #[cfg(test)]
            Self::QuantizedPoints => "quantized points are not supported",
            Self::FaceList => "face list is malformed",
            #[cfg(test)]
            Self::ConnectivityStream => "connectivity stream is not supported",
            Self::Index => "strip index lies outside the shell",
            Self::Normals => "vertex normal array is malformed",
            Self::UnsupportedNormals => "vertex normal encoding is not supported",
            #[cfg(test)]
            Self::Grid => "grid dimensions are invalid",
            Self::TooLarge => "mesh exceeds the size caps",
        }
    }

    /// How the shell record is charged when it is given up.
    pub(super) const fn cause(self) -> Cause {
        match self {
            Self::TooLarge | Self::UnsupportedNormals => Cause::Undecoded,
            #[cfg(test)]
            Self::QuantizedPoints | Self::ConnectivityStream => Cause::Undecoded,
            Self::Missing | Self::NotShell | Self::Points | Self::FaceList | Self::Index => {
                Cause::Unreadable
            }
            Self::Normals => Cause::Unreadable,
            #[cfg(test)]
            Self::Grid => Cause::Unreadable,
        }
    }
}

/// An affine in the stream convention: `p' = p * R + t`.
pub(super) fn apply(matrix: &[f32; 12], point: [f64; 3]) -> [f64; 3] {
    let m: [f64; 12] = matrix.map(f64::from);
    let [x, y, z] = point;
    let [r0, r1, r2, r3, r4, r5, r6, r7, r8, tx, ty, tz] = m;
    [
        x * r0 + y * r3 + z * r6 + tx,
        x * r1 + y * r4 + z * r7 + ty,
        x * r2 + y * r5 + z * r8 + tz,
    ]
}

/// Determinant of the linear part of `matrix`.
pub(super) fn determinant(matrix: &[f32; 12]) -> f64 {
    let [r0, r1, r2, r3, r4, r5, r6, r7, r8, _, _, _] = matrix.map(f64::from);
    r0 * (r4 * r8 - r5 * r7) - r1 * (r3 * r8 - r5 * r6) + r2 * (r3 * r7 - r4 * r6)
}

/// The triangles of one strip, counter-clockwise.
pub(super) fn strip_triangles(strip: &[u32], out: &mut Vec<[u32; 3]>) {
    for (i, window) in strip.windows(3).enumerate() {
        if let [a, b, c] = *window {
            out.push(if i % 2 == 0 { [a, b, c] } else { [b, a, c] });
        }
    }
}

/// Resolves object `id` to its source shell and the affine to apply.
fn resolve<'a>(scene: &Scene<'a>, id: u32) -> Result<(Shell<'a>, Option<[f32; 12]>), ShellError> {
    let mut current = id;
    let mut affine: Option<[f32; 12]> = None;
    for _ in 0..MAX_INSTANCE_CHAIN {
        match scene.objects.get(&current).map(|stored| stored.object) {
            None => return Err(ShellError::Missing),
            Some(Object::Shell(shell)) => return Ok((shell, affine)),
            Some(Object::Instance(instance)) => {
                if affine.is_some() {
                    // A chained instance would need a composed affine; the
                    // stream never nests them.
                    return Err(ShellError::NotShell);
                }
                affine = Some(instance.matrix);
                current = u32::try_from(instance.source).map_err(|_| ShellError::Missing)?;
            }
        }
    }
    Err(ShellError::NotShell)
}

/// Appends transformed points, triangles, and optional normals to `mesh`.
fn append_decoded(
    points: Vec<[f64; 3]>,
    triangles: Vec<[u32; 3]>,
    normals: Option<Vec<[f64; 3]>>,
    affine: Option<&[f32; 12]>,
    world: Option<&[f32; 12]>,
    limits: (usize, usize),
    mesh: &mut MeshData,
) -> Result<(), ShellError> {
    let (max_positions, max_triangles) = limits;
    let positions_fit = mesh
        .positions
        .len()
        .checked_add(points.len())
        .is_some_and(|total| total <= max_positions);
    let triangles_fit = mesh
        .triangles
        .len()
        .checked_add(triangles.len())
        .is_some_and(|total| total <= max_triangles);
    if !positions_fit || !triangles_fit {
        return Err(ShellError::TooLarge);
    }
    let base = u32::try_from(mesh.positions.len()).map_err(|_| ShellError::TooLarge)?;
    let flip = world.is_some_and(|matrix| determinant(matrix) < 0.0);
    let was_empty = mesh.positions.is_empty();
    for point in points {
        let local = match affine {
            Some(matrix) => apply(matrix, point),
            None => point,
        };
        let placed = match world {
            Some(matrix) => apply(matrix, local),
            None => local,
        };
        mesh.positions
            .push(placed.map(|v| v * MILLIMETRES_PER_METRE));
    }
    match normals {
        Some(values) if was_empty || mesh.normals.is_some() => {
            let target = mesh.normals.get_or_insert_with(Vec::new);
            target.reserve(values.len());
            for normal in values {
                let local = match affine {
                    Some(matrix) => transform_normal(matrix, normal, false),
                    None => normal,
                };
                let placed = match world {
                    Some(matrix) => transform_normal(matrix, local, flip),
                    None => local,
                };
                target.push(placed);
            }
        }
        _ => mesh.normals = None,
    }
    for [a, b, c] in triangles {
        let shifted = |index: u32| base.checked_add(index).ok_or(ShellError::TooLarge);
        let (a, b, c) = (shifted(a)?, shifted(b)?, shifted(c)?);
        mesh.triangles
            .push(if flip { [a, c, b] } else { [a, b, c] });
    }
    Ok(())
}

/// Appends a decoded `shell` record to `mesh`. `world` is applied after the
/// instance `affine`. Triangles and normals flip when `world` mirrors.
pub(super) fn append_shell_data(
    shell: &DecodedShell<'_>,
    affine: Option<&[f32; 12]>,
    world: Option<&[f32; 12]>,
    limits: (usize, usize),
    mesh: &mut MeshData,
) -> Result<(), ShellError> {
    let remaining_tris = limits
        .1
        .checked_sub(mesh.triangles.len())
        .ok_or(ShellError::TooLarge)?;
    let triangles = decode_faces(shell.vertex_count, shell.faces, remaining_tris)?;
    let points = decode_points(shell.vertex_count, shell.points)?;
    let normals = match shell.normals {
        Some(record) => Some(decode_normals(shell.vertex_count, record)?),
        None => None,
    };
    append_decoded(points, triangles, normals, affine, world, limits, mesh)
}

/// Appends a rectangular `grid` record to `mesh`. Grids carry no vertex
/// normals, so `mesh.normals` is cleared.
#[cfg(test)]
pub(super) fn append_grid(
    grid: &Grid<'_>,
    world: Option<&[f32; 12]>,
    limits: (usize, usize),
    mesh: &mut MeshData,
) -> Result<(), ShellError> {
    let remaining = (
        limits
            .0
            .checked_sub(mesh.positions.len())
            .ok_or(ShellError::TooLarge)?,
        limits
            .1
            .checked_sub(mesh.triangles.len())
            .ok_or(ShellError::TooLarge)?,
    );
    let (points, triangles) = decode_grid(grid, remaining)?;
    append_decoded(points, triangles, None, None, world, limits, mesh)
}

/// Appends the shell of object `id` to `mesh`. `world` is applied after the
/// instance affine. Triangles flip when `world` mirrors.
pub(super) fn append_shell(
    scene: &Scene<'_>,
    id: u32,
    world: Option<&[f32; 12]>,
    limits: (usize, usize),
    mesh: &mut MeshData,
) -> Result<(), ShellError> {
    let (shell, affine) = resolve(scene, id)?;
    let Some((&width, values)) = shell.facelist.split_first() else {
        return Err(ShellError::FaceList);
    };
    let vertex_count = u32::try_from(shell.points.len() / 12).map_err(|_| ShellError::TooLarge)?;
    let trimmed_points = &shell.points[..(shell.points.len() / 12) * 12];
    let decoded = DecodedShell {
        vertex_count,
        points: Points::Raw(trimmed_points),
        faces: Faces::List { width, values },
        normals: None,
    };
    append_shell_data(&decoded, affine.as_ref(), world, limits, mesh)
}

#[cfg(test)]
mod tests;
