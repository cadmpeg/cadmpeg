// SPDX-License-Identifier: Apache-2.0
//! Shell decoding into millimetres, with instance affines and optional vertex
//! normals.
//!
//! A shell carries vertices in metres, a face list of unsigned triangle strips
//! (8, 16, or 32 bits wide), and optional vertex normals. Strip triangle `i` is
//! `(s[i], s[i+1], s[i+2])` for even `i` and `(s[i+1], s[i], s[i+2])` for odd
//! `i`, which makes every triangle counter-clockwise seen from outside. A
//! shell instance applies an affine to the points and normals of a source
//! shell and reuses its strips unchanged. Lengths leave this module in
//! millimetres.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::transform::Transform;
use cadmpeg_ir::unknown::part::Cause;

use super::mesh_decode::{decode_faces, decode_normals, decode_points, transform_normal};
use super::tree::{Object, SegmentTree};
use super::walk::Shell;

pub(super) const MILLIMETRES_PER_METRE: f64 =
    cadmpeg_ir::scalar::Magnification::MILLIMETERS_PER_METER.get();
// resource-cap: MAX_INSTANCE_CHAIN = 4
const MAX_INSTANCE_CHAIN: usize = 8;

#[derive(Debug, Default)]
pub(super) struct MeshData {
    pub(super) positions: Vec<[f64; 3]>,
    pub(super) triangles: Vec<[u32; 3]>,
    pub(super) normals: Option<Vec<[f64; 3]>>,
    pub(super) dropped_normal_shells: usize,
    pub(super) dropped_normals_error: Option<ShellError>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum ShellError {
    Missing,
    NotShell,
    Points,
    QuantizedPoints,
    FaceList,
    ConnectivityStream,
    Index,
    Normals,
    UnsupportedNormals,
    TooLarge,
}

impl ShellError {
    pub(super) const fn text(self) -> &'static str {
        match self {
            Self::Missing => "object is missing from the store",
            Self::NotShell => "object is not a shell",
            Self::Points => "point array is malformed",
            Self::QuantizedPoints => "quantized points are not supported",
            Self::FaceList => "face list is malformed",
            Self::ConnectivityStream => "connectivity stream is not supported",
            Self::Index => "strip index lies outside the shell",
            Self::Normals => "vertex normal array is malformed",
            Self::UnsupportedNormals => "vertex normal encoding is not supported",
            Self::TooLarge => "mesh exceeds the size caps",
        }
    }

    pub(super) const fn cause(self) -> Cause {
        match self {
            Self::TooLarge
            | Self::UnsupportedNormals
            | Self::QuantizedPoints
            | Self::ConnectivityStream => Cause::Undecoded,
            Self::Missing
            | Self::NotShell
            | Self::Points
            | Self::FaceList
            | Self::Index
            | Self::Normals => Cause::Unreadable,
        }
    }
}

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

#[cfg(test)]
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

struct ResolvedShell<'a> {
    shell: Shell<'a>,
    attributes: &'a [u8],
    affine: Option<[f32; 12]>,
}

fn resolve<'a>(tree: &SegmentTree<'a>, id: u32) -> Result<ResolvedShell<'a>, ShellError> {
    let mut current = id;
    let mut affine: Option<[f32; 12]> = None;
    for _ in 0..MAX_INSTANCE_CHAIN {
        match tree.objects.get(&current).map(|stored| stored.object) {
            None => return Err(ShellError::Missing),
            Some(Object::Shell(stored)) => {
                return Ok(ResolvedShell {
                    shell: stored.shell,
                    attributes: stored.attributes,
                    affine,
                });
            }
            Some(Object::Instance(instance)) => {
                if affine.is_some() {
                    return Err(ShellError::NotShell);
                }
                affine = Some(instance.matrix);
                current = u32::try_from(instance.source).map_err(|_| ShellError::Missing)?;
            }
        }
    }
    Err(ShellError::NotShell)
}

pub(super) fn append_shell_with_attrs<'a>(
    tree: &SegmentTree<'a>,
    id: u32,
    world: Option<Transform>,
    unit_scale: f64,
    limits: (usize, usize),
    mesh: &mut MeshData,
) -> Result<&'a [u8], ShellError> {
    let ResolvedShell {
        shell,
        attributes,
        affine,
    } = resolve(tree, id)?;
    append_shell_data(&shell, affine.as_ref(), world, unit_scale, limits, mesh)?;
    Ok(attributes)
}

#[derive(Clone, Copy)]
struct Placement<'a> {
    affine: Option<&'a [f32; 12]>,
    world: Option<Transform>,
    unit_scale: f64,
}

fn append_decoded(
    points: Vec<[f64; 3]>,
    triangles: Vec<[u32; 3]>,
    normals: Option<Vec<[f64; 3]>>,
    placement: Placement<'_>,
    limits: (usize, usize),
    mesh: &mut MeshData,
) -> Result<(), ShellError> {
    let Placement {
        affine,
        world,
        unit_scale,
    } = placement;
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
    let flip = world.is_some_and(|matrix| matrix.orientation().is_some_and(|sign| sign < 0.0));
    let was_empty = mesh.positions.is_empty();
    for point in points {
        let local = match affine {
            Some(matrix) => apply(matrix, point),
            None => point,
        };
        let placed = match world {
            Some(matrix) => {
                let p = matrix
                    .apply_point(Point3::from(local))
                    .ok_or(ShellError::Points)?
                    .get();
                [p.x, p.y, p.z]
            }
            None => local,
        };
        mesh.positions.push(placed.map(|v| v * unit_scale));
    }
    match (normals, mesh.dropped_normals_error) {
        (Some(values), None) if was_empty || mesh.normals.is_some() => {
            let target = mesh.normals.get_or_insert_with(Vec::new);
            target.reserve(values.len());
            for normal in values {
                let local = match affine {
                    Some(matrix) => transform_normal(matrix, normal, false),
                    None => normal,
                };
                let placed = match world {
                    Some(matrix) => {
                        matrix
                            .apply_normal(Vector3::from(local))
                            .map_or(local, |unit| {
                                let raw = unit.as_raw();
                                [raw.x, raw.y, raw.z]
                            })
                    }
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

pub(super) fn append_shell_data(
    shell: &Shell<'_>,
    affine: Option<&[f32; 12]>,
    world: Option<Transform>,
    unit_scale: f64,
    limits: (usize, usize),
    mesh: &mut MeshData,
) -> Result<(), ShellError> {
    let remaining_tris = limits
        .1
        .checked_sub(mesh.triangles.len())
        .ok_or(ShellError::TooLarge)?;
    let triangles = decode_faces(shell.vertex_count, shell.faces, remaining_tris)?;
    let points = decode_points(shell.vertex_count, shell.points)?;
    let (normals, dropped_normal) = match shell.normals {
        Some(record) => match decode_normals(shell.vertex_count, record) {
            Ok(values) => (Some(values), None),
            Err(error) => (None, Some(error)),
        },
        None => (None, None),
    };
    append_decoded(
        points,
        triangles,
        normals,
        Placement {
            affine,
            world,
            unit_scale,
        },
        limits,
        mesh,
    )?;
    if let Some(error) = dropped_normal {
        mesh.normals = None;
        mesh.dropped_normal_shells = mesh
            .dropped_normal_shells
            .checked_add(1)
            .ok_or(ShellError::TooLarge)?;
        mesh.dropped_normals_error.get_or_insert(error);
    }
    Ok(())
}

#[cfg(test)]
pub(super) fn append_shell(
    tree: &SegmentTree<'_>,
    id: u32,
    world: Option<Transform>,
    unit_scale: f64,
    limits: (usize, usize),
    mesh: &mut MeshData,
) -> Result<(), ShellError> {
    let ResolvedShell { shell, affine, .. } = resolve(tree, id)?;
    append_shell_data(&shell, affine.as_ref(), world, unit_scale, limits, mesh)
}

#[cfg(test)]
mod tests;
