// SPDX-License-Identifier: Apache-2.0
//! Decoding of shell points, face lists, and vertex normals.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use cadmpeg_ir::tessellation::{strip_indices, StripSwap};
use std::f64::consts::PI;

use cadmpeg_core::decode::View;

use super::shape::ShellError;
use super::walk::{Faces, Normals, Points};

const TRIPLE_BYTES: usize = 12;
const WIDTH_8: u8 = 8;
const WIDTH_16: u8 = 16;
const WIDTH_32: u8 = 32;
/// Normal encoding scheme: raw little-endian `f32` triples.
const NORMALS_RAW: u8 = 0;
/// Normal encoding scheme: quantized polar `(theta, phi)` pairs packed
/// MSB-first in little-endian `u32` words.
const NORMALS_POLAR: u8 = 7;
const NARROWEST_QUANTIZED_BITS: u8 = 2;
const WIDEST_QUANTIZED_BITS: u8 = 31;

fn raw_triples(
    vertex_count: u32,
    bytes: &[u8],
    fault: ShellError,
) -> Result<Vec<[f64; 3]>, ShellError> {
    let count = usize::try_from(vertex_count).map_err(|_| ShellError::TooLarge)?;
    let expected = count
        .checked_mul(TRIPLE_BYTES)
        .ok_or(ShellError::TooLarge)?;
    if bytes.len() != expected {
        return Err(fault);
    }
    let mut view = View::over_retained(bytes);
    let mut triples = Vec::with_capacity(count);
    for _ in 0..count {
        let (Some(x), Some(y), Some(z)) = (view.f32_le(), view.f32_le(), view.f32_le()) else {
            return Err(fault);
        };
        triples.push([f64::from(x), f64::from(y), f64::from(z)]);
    }
    Ok(triples)
}

pub(super) fn decode_points(
    vertex_count: u32,
    points: Points<'_>,
) -> Result<Vec<[f64; 3]>, ShellError> {
    match points {
        Points::Raw(bytes) => raw_triples(vertex_count, bytes, ShellError::Points),
        Points::Quantized => Err(ShellError::QuantizedPoints),
    }
}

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
        Faces::Connectivity => return Err(ShellError::ConnectivityStream),
    };
    let stride = match width {
        WIDTH_8 => 1_usize,
        WIDTH_16 => 2_usize,
        WIDTH_32 => 4_usize,
        _ => return Err(ShellError::FaceList),
    };
    if values.len().checked_rem(stride) != Some(0) {
        return Err(ShellError::FaceList);
    }
    if values.is_empty() {
        return Ok(Vec::new());
    }
    let mut remaining = values
        .len()
        .checked_div(stride)
        .ok_or(ShellError::FaceList)?;
    let mut view = View::over_retained(values);
    let mut triangles = Vec::new();
    let mut strip = Vec::new();
    while remaining > 0 {
        let count_u32 = next_face_value(&mut view, width).ok_or(ShellError::FaceList)?;
        remaining = remaining.checked_sub(1).ok_or(ShellError::FaceList)?;
        let count = usize::try_from(count_u32).map_err(|_| ShellError::FaceList)?;
        if count > remaining {
            return Err(ShellError::FaceList);
        }
        remaining = remaining.checked_sub(count).ok_or(ShellError::FaceList)?;
        if count >= 3 {
            let tri_count = count.checked_sub(2).ok_or(ShellError::FaceList)?;
            let total = triangles
                .len()
                .checked_add(tri_count)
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
        triangles.extend(strip_indices(strip.iter().copied(), StripSwap::Leading));
    }
    Ok(triangles)
}

pub(super) fn decode_normals(
    vertex_count: u32,
    normals: Normals<'_>,
) -> Result<Vec<[f64; 3]>, ShellError> {
    match normals.scheme {
        NORMALS_RAW => {
            let values = raw_triples(vertex_count, normals.values, ShellError::Normals)?;
            if !values.iter().flatten().all(|value| value.is_finite()) {
                return Err(ShellError::Normals);
            }
            Ok(values)
        }
        NORMALS_POLAR => decode_polar_normals(vertex_count, normals.bits, normals.values),
        _ => Err(ShellError::UnsupportedNormals),
    }
}

/// Whether quantized samples with `(width, bits)` pack sequentially as raw
/// bytes instead of MSB-first in little-endian 32-bit words.
pub(super) const fn is_byte_packed(width: u8, bits: u8) -> bool {
    width == 3 && bits == 8
}

/// Reads one `bits`-wide (`2..=31`) unsigned code packed according to
/// [`is_byte_packed`] for `(width, bits)`: sequential bytes when true, or
/// MSB-first in little-endian 32-bit words otherwise.
pub(super) fn read_quantized_code(bytes: &[u8], sample: u64, bits: u8, width: u8) -> Option<u32> {
    if !(NARROWEST_QUANTIZED_BITS..=WIDEST_QUANTIZED_BITS).contains(&bits) {
        return None;
    }
    if is_byte_packed(width, bits) {
        return usize::try_from(sample)
            .ok()
            .and_then(|i| bytes.get(i))
            .copied()
            .map(u32::from);
    }
    let bits_u32 = u32::from(bits);
    let max_code = 1_u32.checked_shl(bits_u32)?.checked_sub(1)?;
    let pos = sample.checked_mul(u64::from(bits_u32))?;
    let at = usize::try_from((pos / 32).checked_mul(4)?).ok()?;
    let offset = u32::try_from(pos % 32).ok()?;
    let word = View::u32_le_at(bytes, at)?;
    let end_bit = offset.checked_add(bits_u32)?;
    if end_bit <= 32 {
        let shift = 32_u32.checked_sub(end_bit)?;
        Some(word.checked_shr(shift)? & max_code)
    } else {
        let tail = end_bit.checked_sub(32)?;
        let next_shift = 32_u32.checked_sub(tail)?;
        let next = View::u32_le_at(bytes, at.checked_add(4)?)?;
        Some((word.checked_shl(tail)? | next.checked_shr(next_shift)?) & max_code)
    }
}

pub(super) fn dequantize_code(code: u32, bits: u8, lo: f64, hi: f64) -> Option<f64> {
    let max_code = 1_u32.checked_shl(u32::from(bits))?.checked_sub(1)?;
    if bits == 0 || code > max_code {
        return None;
    }
    let value = if code == 0 {
        lo
    } else if code == max_code {
        hi
    } else {
        lo + (hi - lo) * (f64::from(code) / f64::from(max_code))
    };
    Some(value)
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
    let mut out = Vec::with_capacity(count);
    for v in 0..u64::from(vertex_count) {
        let sample_base = v.checked_mul(2).ok_or(ShellError::TooLarge)?;
        let phi_sample = sample_base.checked_add(1).ok_or(ShellError::TooLarge)?;
        let theta_code =
            read_quantized_code(values, sample_base, bits, 2).ok_or(ShellError::Normals)?;
        let phi_code =
            read_quantized_code(values, phi_sample, bits, 2).ok_or(ShellError::Normals)?;
        let theta = dequantize_code(theta_code, bits, -PI, PI).ok_or(ShellError::Normals)?;
        let phi = dequantize_code(phi_code, bits, 0.0, PI).ok_or(ShellError::Normals)?;
        let sin_phi = phi.sin();
        out.push([sin_phi * theta.cos(), phi.cos(), sin_phi * theta.sin()]);
    }
    Ok(out)
}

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
