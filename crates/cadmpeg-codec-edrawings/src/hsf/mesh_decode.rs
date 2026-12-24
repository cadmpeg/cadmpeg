// SPDX-License-Identifier: Apache-2.0
//! Decoding of shell points, face lists, vertex normals, and rectangular grids.

use std::f64::consts::PI;

use cadmpeg_core::decode::View;

#[cfg(test)]
use super::mesh_types::Grid;
use super::mesh_types::{Faces, Normals, Points};
use super::shape::{strip_triangles, ShellError};

/// Decoded grid points (in metres) and row-major triangles.
#[cfg(test)]
pub(super) type GridMesh = (Vec<[f64; 3]>, Vec<[u32; 3]>);

/// Size of one raw `f32` XYZ triple in bytes.
const TRIPLE_BYTES: usize = 12;
/// Index width marker of an 8-bit face list.
const WIDTH_8: u8 = 8;
/// Index width marker of a 16-bit face list.
const WIDTH_16: u8 = 16;
/// Index width marker of a 32-bit face list.
const WIDTH_32: u8 = 32;
/// Normal encoding scheme: raw little-endian `f32` triples.
const NORMALS_RAW: u8 = 0;
/// Normal encoding scheme: quantized polar `(theta, phi)` pairs packed
/// MSB-first in little-endian `u32` words.
const NORMALS_POLAR: u8 = 7;
/// Narrowest accepted bit width for quantized polar normals.
const NARROWEST_QUANTIZED_BITS: u8 = 2;
/// Widest accepted bit width for quantized polar normals.
const WIDEST_QUANTIZED_BITS: u8 = 31;

/// Decodes `vertex_count` point positions in metres.
pub(super) fn decode_points(
    vertex_count: u32,
    points: Points<'_>,
) -> Result<Vec<[f64; 3]>, ShellError> {
    match points {
        Points::Raw(bytes) => {
            let count = usize::try_from(vertex_count).map_err(|_| ShellError::TooLarge)?;
            let expected = count
                .checked_mul(TRIPLE_BYTES)
                .ok_or(ShellError::TooLarge)?;
            if bytes.len() != expected {
                return Err(ShellError::Points);
            }
            let mut view = View::over_retained(bytes);
            let mut out = Vec::with_capacity(count);
            for _ in 0..count {
                let (Some(x), Some(y), Some(z)) = (view.f32_le(), view.f32_le(), view.f32_le())
                else {
                    return Err(ShellError::Points);
                };
                out.push([f64::from(x), f64::from(y), f64::from(z)]);
            }
            Ok(out)
        }
        #[cfg(test)]
        Points::Quantized { .. } => Err(ShellError::QuantizedPoints),
    }
}

/// Reads one unsigned face-list entry of `width` bits from `view`.
fn next_face_value(view: &mut View<'_>, width: u8) -> Option<u32> {
    match width {
        WIDTH_8 => view.u8().map(u32::from),
        WIDTH_16 => view.u16_le().map(u32::from),
        WIDTH_32 => view.u32_le(),
        _ => None,
    }
}

/// Decodes shell face connectivity into counter-clockwise triangles.
pub(super) fn decode_faces(
    vertex_count: u32,
    faces: Faces<'_>,
    max_triangles: usize,
) -> Result<Vec<[u32; 3]>, ShellError> {
    let (width, values) = match faces {
        Faces::List { width, values } => (width, values),
        #[cfg(test)]
        Faces::Connectivity { .. } => return Err(ShellError::ConnectivityStream),
    };
    let stride = match width {
        WIDTH_8 => 1_usize,
        WIDTH_16 => 2_usize,
        WIDTH_32 => 4_usize,
        _ => return Err(ShellError::FaceList),
    };
    if values.len() % stride != 0 {
        return Err(ShellError::FaceList);
    }
    if values.is_empty() {
        return Ok(Vec::new());
    }
    let mut remaining = values.len() / stride;
    let mut view = View::over_retained(values);
    let mut triangles = Vec::new();
    let mut strip = Vec::new();
    while remaining > 0 {
        let count_u32 = next_face_value(&mut view, width).ok_or(ShellError::FaceList)?;
        remaining -= 1;
        let count = usize::try_from(count_u32).map_err(|_| ShellError::FaceList)?;
        if count > remaining {
            return Err(ShellError::FaceList);
        }
        remaining -= count;
        if count >= 3 {
            let total = triangles
                .len()
                .checked_add(count - 2)
                .ok_or(ShellError::TooLarge)?;
            if total > max_triangles {
                return Err(ShellError::TooLarge);
            }
        }
        strip.clear();
        strip.reserve(count);
        for _ in 0..count {
            let index = next_face_value(&mut view, width).ok_or(ShellError::FaceList)?;
            if index >= vertex_count {
                return Err(ShellError::Index);
            }
            strip.push(index);
        }
        strip_triangles(&strip, &mut triangles);
    }
    Ok(triangles)
}

/// Decodes per-vertex unit normals aligned with the shell vertices.
pub(super) fn decode_normals(
    vertex_count: u32,
    normals: Normals<'_>,
) -> Result<Vec<[f64; 3]>, ShellError> {
    let count = usize::try_from(vertex_count).map_err(|_| ShellError::TooLarge)?;
    match normals.scheme {
        NORMALS_RAW => {
            let expected = count
                .checked_mul(TRIPLE_BYTES)
                .ok_or(ShellError::TooLarge)?;
            if normals.values.len() != expected {
                return Err(ShellError::Normals);
            }
            let mut view = View::over_retained(normals.values);
            let mut out = Vec::with_capacity(count);
            for _ in 0..count {
                let (Some(x), Some(y), Some(z)) = (view.f32_le(), view.f32_le(), view.f32_le())
                else {
                    return Err(ShellError::Normals);
                };
                if !x.is_finite() || !y.is_finite() || !z.is_finite() {
                    return Err(ShellError::Normals);
                }
                out.push([f64::from(x), f64::from(y), f64::from(z)]);
            }
            Ok(out)
        }
        NORMALS_POLAR => decode_polar_normals(vertex_count, normals.bits, normals.values),
        _ => Err(ShellError::UnsupportedNormals),
    }
}

/// Decodes scheme-7 quantized polar normals `(theta, phi)` packed MSB-first in
/// little-endian 32-bit words, where `theta` spans `[-pi, pi]` and `phi` spans
/// `[0, pi]`.
fn decode_polar_normals(
    vertex_count: u32,
    bits: u8,
    values: &[u8],
) -> Result<Vec<[f64; 3]>, ShellError> {
    if !(NARROWEST_QUANTIZED_BITS..=WIDEST_QUANTIZED_BITS).contains(&bits) {
        return Err(ShellError::UnsupportedNormals);
    }
    let count = usize::try_from(vertex_count).map_err(|_| ShellError::TooLarge)?;
    let samples = u64::from(vertex_count)
        .checked_mul(2)
        .ok_or(ShellError::TooLarge)?;
    let total_bits = samples
        .checked_mul(u64::from(bits))
        .ok_or(ShellError::TooLarge)?;
    let word_count_u64 = total_bits.div_ceil(32);
    let expected_bytes = word_count_u64.checked_mul(4).ok_or(ShellError::TooLarge)?;
    let expected_usize = usize::try_from(expected_bytes).map_err(|_| ShellError::TooLarge)?;
    if values.len() != expected_usize {
        return Err(ShellError::Normals);
    }
    let word_count = usize::try_from(word_count_u64).map_err(|_| ShellError::TooLarge)?;
    let mut view = View::over_retained(values);
    let mut words = Vec::with_capacity(word_count);
    for _ in 0..word_count {
        words.push(view.u32_le().ok_or(ShellError::Normals)?);
    }
    let bits_u32 = u32::from(bits);
    let max_code = (1_u32 << bits_u32) - 1;
    let max_f = f64::from(max_code);
    let read_code = |sample_index: u64| -> Result<u32, ShellError> {
        let bit_pos = sample_index
            .checked_mul(u64::from(bits_u32))
            .ok_or(ShellError::Normals)?;
        let word_index = usize::try_from(bit_pos / 32).map_err(|_| ShellError::Normals)?;
        let offset = u32::try_from(bit_pos % 32).map_err(|_| ShellError::Normals)?;
        let word = *words.get(word_index).ok_or(ShellError::Normals)?;
        if offset + bits_u32 <= 32 {
            Ok((word >> (32 - offset - bits_u32)) & max_code)
        } else {
            let tail = offset + bits_u32 - 32;
            let next = *words.get(word_index + 1).ok_or(ShellError::Normals)?;
            Ok(((word << tail) | (next >> (32 - tail))) & max_code)
        }
    };
    let dequantize = |code: u32, lo: f64, hi: f64| -> f64 {
        if code == 0 {
            lo
        } else if code == max_code {
            hi
        } else {
            lo + (hi - lo) * (f64::from(code) / max_f)
        }
    };
    let mut out = Vec::with_capacity(count);
    for v in 0..u64::from(vertex_count) {
        let theta_code = read_code(v * 2)?;
        let phi_code = read_code(v * 2 + 1)?;
        let theta = dequantize(theta_code, -PI, PI);
        let phi = dequantize(phi_code, 0.0, PI);
        let sin_phi = phi.sin();
        out.push([sin_phi * theta.cos(), phi.cos(), sin_phi * theta.sin()]);
    }
    Ok(out)
}

/// Decodes a rectangular grid into points in metres and counter-clockwise
/// row-major triangles.
#[cfg(test)]
pub(super) fn decode_grid(grid: &Grid<'_>, limits: (usize, usize)) -> Result<GridMesh, ShellError> {
    if grid.rows < 2 || grid.columns < 2 {
        return Err(ShellError::Grid);
    }
    let vertex_count = grid
        .rows
        .checked_mul(grid.columns)
        .ok_or(ShellError::TooLarge)?;
    let cells = u64::from(grid.rows - 1)
        .checked_mul(u64::from(grid.columns - 1))
        .ok_or(ShellError::TooLarge)?;
    let tri_count = cells.checked_mul(2).ok_or(ShellError::TooLarge)?;
    let (max_positions, max_triangles) = limits;
    let vertex_usize = usize::try_from(vertex_count).map_err(|_| ShellError::TooLarge)?;
    let tri_usize = usize::try_from(tri_count).map_err(|_| ShellError::TooLarge)?;
    if vertex_usize > max_positions || tri_usize > max_triangles {
        return Err(ShellError::TooLarge);
    }
    let points = decode_points(vertex_count, grid.points)?;
    let mut triangles = Vec::with_capacity(tri_usize);
    for row in 0..grid.rows - 1 {
        for col in 0..grid.columns - 1 {
            let a = row * grid.columns + col;
            let b = a + grid.columns;
            triangles.push([a, b, a + 1]);
            triangles.push([b + 1, a + 1, b]);
        }
    }
    Ok((points, triangles))
}

/// Transforms a vertex normal through the cofactor matrix of `matrix`
/// (row-vector convention), negating it when triangle winding flips.
pub(super) fn transform_normal(matrix: &[f32; 12], normal: [f64; 3], flip: bool) -> [f64; 3] {
    let [r0, r1, r2, r3, r4, r5, r6, r7, r8, _, _, _] = matrix.map(f64::from);
    // Cofactor matrix of R in row-major order: transforms row-vector normals
    // consistently with p' = p * R + t, including non-uniform scale.
    let c00 = r4 * r8 - r5 * r7;
    let c01 = -(r3 * r8 - r5 * r6);
    let c02 = r3 * r7 - r4 * r6;
    let c10 = -(r1 * r8 - r2 * r7);
    let c11 = r0 * r8 - r2 * r6;
    let c12 = -(r0 * r7 - r1 * r6);
    let c20 = r1 * r5 - r2 * r4;
    let c21 = -(r0 * r5 - r2 * r3);
    let c22 = r0 * r4 - r1 * r3;
    let [nx, ny, nz] = normal;
    let sign = if flip { -1.0 } else { 1.0 };
    let out = [
        sign * (nx * c00 + ny * c10 + nz * c20),
        sign * (nx * c01 + ny * c11 + nz * c21),
        sign * (nx * c02 + ny * c12 + nz * c22),
    ];
    let len = (out[0] * out[0] + out[1] * out[1] + out[2] * out[2]).sqrt();
    if len > 0.0 && len.is_finite() {
        [out[0] / len, out[1] / len, out[2] / len]
    } else {
        out
    }
}

#[cfg(test)]
mod tests;
