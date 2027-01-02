// SPDX-License-Identifier: Apache-2.0
//! ISO 32000-1 §7.4.4.4 TIFF Predictor 2 and PNG predictors (10–15).
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]
#![cfg_attr(not(test), deny(clippy::indexing_slicing))]

use cadmpeg_core::decode::{bounded_len, DecodeContext, ExpandSpec, View};
use cadmpeg_core::CodecError;

/// Decoded predictor parameters from a PDF `/DecodeParms` dictionary.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct PredictorParams {
    /// Predictor code (`1` = none, `2` = TIFF horizontal differencing, `10..=15` = PNG).
    pub(crate) predictor: u32,
    /// Number of color components per sample (default `1`).
    pub(crate) colors: usize,
    /// Bits per color component (default `8`; valid values `1`, `2`, `4`, `8`, `16`).
    pub(crate) bits_per_component: usize,
    /// Samples per row (default `1`).
    pub(crate) columns: usize,
}

impl Default for PredictorParams {
    fn default() -> Self {
        Self {
            predictor: 1,
            colors: 1,
            bits_per_component: 8,
            columns: 1,
        }
    }
}

/// Applies the predictor specified by `params` to `data`, charging expanded
/// output bytes to `ctx`.
pub(crate) fn apply_predictor<'a>(
    ctx: &DecodeContext<'a>,
    source: View<'a>,
    params: PredictorParams,
) -> Result<View<'a>, CodecError> {
    if params.predictor == 1 {
        return Ok(source);
    }
    let data = source.window();
    if params.colors == 0 || params.columns == 0 {
        return Err(CodecError::Malformed(
            "PDF predictor requires positive /Colors and /Columns".into(),
        ));
    }
    if !matches!(params.bits_per_component, 1 | 2 | 4 | 8 | 16) {
        return Err(CodecError::malformed(format_args!(
            "PDF predictor has invalid /BitsPerComponent {}",
            params.bits_per_component
        )));
    }
    let sample_bits = params
        .colors
        .checked_mul(params.bits_per_component)
        .ok_or_else(|| CodecError::Malformed("PDF predictor sample width overflow".into()))?;
    let row_bits = sample_bits
        .checked_mul(params.columns)
        .ok_or_else(|| CodecError::Malformed("PDF predictor row width overflow".into()))?;
    let row_bytes = row_bits
        .checked_add(7)
        .map(|v| v / 8)
        .filter(|&v| v > 0)
        .ok_or_else(|| CodecError::Malformed("PDF predictor row length overflow".into()))?;
    let bytes_per_pixel = sample_bits
        .checked_add(7)
        .map(|v| (v / 8).max(1))
        .ok_or_else(|| CodecError::Malformed("PDF predictor pixel width overflow".into()))?;

    match params.predictor {
        2 => apply_tiff_predictor(
            ctx,
            data,
            row_bytes,
            params.colors,
            params.bits_per_component,
        ),
        10..=15 => apply_png_predictor(ctx, data, row_bytes, bytes_per_pixel),
        other => Err(CodecError::malformed(format_args!(
            "unsupported PDF /Predictor {other}"
        ))),
    }
}

fn apply_tiff_predictor<'a>(
    ctx: &DecodeContext<'a>,
    data: &[u8],
    row_bytes: usize,
    colors: usize,
    bpc: usize,
) -> Result<View<'a>, CodecError> {
    let mut writer = ctx.begin_expand(ExpandSpec::Unknown)?;
    // A row is never longer than the data, whatever the dictionary states.
    let mut row = Vec::new();
    row.try_reserve_exact(row_bytes.min(data.len()))
        .map_err(|_| CodecError::Malformed("TIFF predictor row allocation failed".into()))?;
    for chunk in data.chunks(row_bytes) {
        row.clear();
        row.extend_from_slice(chunk);
        match bpc {
            8 => {
                for i in colors..row.len() {
                    let prev_idx = i.abs_diff(colors);
                    let Some(&prev) = row.get(prev_idx) else {
                        break;
                    };
                    if let Some(cur) = row.get_mut(i) {
                        // wrapping-exception: TIFF predictor 2 adds component deltas modulo 2^8
                        *cur = cur.wrapping_add(prev);
                    }
                }
            }
            16 => {
                let stride = colors.checked_mul(2).ok_or_else(|| {
                    CodecError::Malformed("TIFF predictor stride overflow".into())
                })?;
                let mut i = stride;
                while let Some(&[cur_hi, cur_lo]) = row.get(i..).and_then(|s| s.get(..2)) {
                    let prev_idx = i.abs_diff(stride);
                    let Some(&[prev_hi, prev_lo]) = row.get(prev_idx..).and_then(|s| s.get(..2))
                    else {
                        break;
                    };
                    // endian-exception: reconstructed-scalar
                    let cur = u16::from_be_bytes([cur_hi, cur_lo]);
                    // endian-exception: reconstructed-scalar
                    let prev = u16::from_be_bytes([prev_hi, prev_lo]);
                    // wrapping-exception: TIFF predictor 2 adds 16-bit component deltas modulo 2^16
                    let [sum_hi, sum_lo] = cur.wrapping_add(prev).to_be_bytes();
                    if let Some(slot) = row.get_mut(i) {
                        *slot = sum_hi;
                    }
                    if let Some(low) = i.checked_add(1) {
                        if let Some(slot) = row.get_mut(low) {
                            *slot = sum_lo;
                        }
                    }
                    i = match i.checked_add(2) {
                        Some(next) => next,
                        None => break,
                    };
                }
            }
            1 | 2 | 4 => {
                let mask = 1_u8
                    .checked_shl(u32::try_from(bpc).unwrap_or(1))
                    .and_then(|v| v.checked_sub(1))
                    .unwrap_or(0);
                let per_byte = 8_usize.checked_div(bpc).ok_or_else(|| {
                    CodecError::Malformed("TIFF predictor bit depth is zero".into())
                })?;
                let total_samples = row
                    .len()
                    .checked_mul(per_byte)
                    .ok_or_else(|| CodecError::Malformed("TIFF sub-byte sample overflow".into()))?;
                let mut samples = Vec::new();
                samples.try_reserve_exact(total_samples).map_err(|_| {
                    CodecError::Malformed("TIFF sub-byte sample allocation failed".into())
                })?;
                for &byte in &row {
                    for s in 0..per_byte {
                        let shift = 8_usize
                            .abs_diff(bpc.checked_mul(s.checked_add(1).unwrap_or(0)).unwrap_or(8));
                        samples.push((byte >> shift) & mask);
                    }
                }
                for i in colors..samples.len() {
                    let prev_idx = i.abs_diff(colors);
                    let Some(&prev) = samples.get(prev_idx) else {
                        break;
                    };
                    if let Some(cur) = samples.get_mut(i) {
                        // wrapping-exception: TIFF sub-byte predictor 2 wraps modulo 2^bpc
                        *cur = cur.wrapping_add(prev) & mask;
                    }
                }
                for (byte_idx, byte) in row.iter_mut().enumerate() {
                    let mut out = 0_u8;
                    for s in 0..per_byte {
                        let sample_idx = byte_idx
                            .checked_mul(per_byte)
                            .and_then(|v| v.checked_add(s))
                            .unwrap_or(samples.len());
                        let val = samples.get(sample_idx).copied().unwrap_or(0);
                        let shift = 8_usize
                            .abs_diff(bpc.checked_mul(s.checked_add(1).unwrap_or(0)).unwrap_or(8));
                        out |= val << shift;
                    }
                    *byte = out;
                }
            }
            _ => {
                return Err(CodecError::malformed(format_args!(
                    "unsupported TIFF predictor /BitsPerComponent {bpc}"
                )));
            }
        }
        writer.write(&row)?;
    }
    writer.finalize()
}

fn apply_png_predictor<'a>(
    ctx: &DecodeContext<'a>,
    data: &[u8],
    row_bytes: usize,
    bpp: usize,
) -> Result<View<'a>, CodecError> {
    let src_row = row_bytes
        .checked_add(1)
        .ok_or_else(|| CodecError::Malformed("PNG predictor row length overflow".into()))?;
    let mut writer = ctx.begin_expand(ExpandSpec::Unknown)?;
    let Ok(max_row) = usize::try_from(ctx.policy().limits.max_decompressed_bytes_per_expand) else {
        return Err(CodecError::Malformed(
            "PDF expansion limit exceeds usize".into(),
        ));
    };
    let row_len_u64 = u64::try_from(row_bytes)
        .map_err(|_| CodecError::Malformed("PNG predictor row length overflows u64".into()))?;
    let bounded = bounded_len(row_len_u64, 1, max_row)
        .ok_or_else(|| CodecError::Malformed("PNG predictor row exceeds expansion limit".into()))?;
    let mut prev_row = ctx.alloc_filled(bounded, 0_u8, "pdf predictor row")?;
    let mut cur_row = ctx.alloc_filled(bounded, 0_u8, "pdf predictor row")?;

    for chunk in data.chunks(src_row) {
        let Some((&filter, payload)) = chunk.split_first() else {
            break;
        };
        let len = payload.len().min(row_bytes);
        match filter {
            0 => {
                if let (Some(dst), Some(src)) = (cur_row.get_mut(..len), payload.get(..len)) {
                    dst.copy_from_slice(src);
                }
            }
            1 => {
                for (i, &p) in payload.iter().take(len).enumerate() {
                    let left = if i >= bpp {
                        cur_row.get(i.abs_diff(bpp)).copied().unwrap_or(0)
                    } else {
                        0
                    };
                    if let Some(dst) = cur_row.get_mut(i) {
                        // wrapping-exception: PNG Sub filter reconstructs modulo 256
                        *dst = p.wrapping_add(left);
                    }
                }
            }
            2 => {
                for (i, &p) in payload.iter().take(len).enumerate() {
                    let up = prev_row.get(i).copied().unwrap_or(0);
                    if let Some(dst) = cur_row.get_mut(i) {
                        // wrapping-exception: PNG Up filter reconstructs modulo 256
                        *dst = p.wrapping_add(up);
                    }
                }
            }
            3 => {
                for (i, &p) in payload.iter().take(len).enumerate() {
                    let left = if i >= bpp {
                        u16::from(cur_row.get(i.abs_diff(bpp)).copied().unwrap_or(0))
                    } else {
                        0
                    };
                    let up = u16::from(prev_row.get(i).copied().unwrap_or(0));
                    let avg = u8::try_from((left.checked_add(up).unwrap_or(0)) / 2).unwrap_or(0);
                    if let Some(dst) = cur_row.get_mut(i) {
                        // wrapping-exception: PNG Average filter reconstructs modulo 256
                        *dst = p.wrapping_add(avg);
                    }
                }
            }
            4 => {
                for (i, &p) in payload.iter().take(len).enumerate() {
                    let left = if i >= bpp {
                        cur_row.get(i.abs_diff(bpp)).copied().unwrap_or(0)
                    } else {
                        0
                    };
                    let up = prev_row.get(i).copied().unwrap_or(0);
                    let up_left = if i >= bpp {
                        prev_row.get(i.abs_diff(bpp)).copied().unwrap_or(0)
                    } else {
                        0
                    };
                    if let Some(dst) = cur_row.get_mut(i) {
                        // wrapping-exception: PNG Paeth filter reconstructs modulo 256
                        *dst = p.wrapping_add(paeth(left, up, up_left));
                    }
                }
            }
            other => {
                return Err(CodecError::malformed(format_args!(
                    "unsupported PNG row filter {other}"
                )));
            }
        }
        if let Some(tail) = cur_row.get_mut(len..) {
            tail.fill(0);
        }
        let out = cur_row
            .get(..len)
            .ok_or_else(|| CodecError::Malformed("PNG predictor row slice out of bounds".into()))?;
        writer.write(out)?;
        prev_row.copy_from_slice(&cur_row);
    }

    writer.finalize()
}

fn paeth(a: u8, b: u8, c: u8) -> u8 {
    let ai = i32::from(a);
    let bi = i32::from(b);
    let ci = i32::from(c);
    let p = ai
        .checked_add(bi)
        .and_then(|v| v.checked_sub(ci))
        .unwrap_or(0);
    let pa = p.abs_diff(ai);
    let pb = p.abs_diff(bi);
    let pc = p.abs_diff(ci);
    if pa <= pb && pa <= pc {
        a
    } else if pb <= pc {
        b
    } else {
        c
    }
}

#[cfg(test)]
mod tests {
    use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};

    use cadmpeg_core::decode::View;

    use super::{apply_predictor, PredictorParams};

    #[test]
    fn decodes_png_up_predictor_for_xref_rows() {
        let input = [
            2, 0x01, 0x00, 0x10, 0x00, // row 0: [1, 0, 16, 0]
            2, 0x00, 0x00, 0x05, 0x00, // row 1: [1, 0, 21, 0]
            2, 0x01, 0x00, 0x02, 0x01, // row 2: [2, 0, 23, 1]
        ];
        let params = PredictorParams {
            predictor: 12,
            colors: 1,
            bits_per_component: 8,
            columns: 4,
        };
        let arena = DecodeArena::new();
        let (ctx, _) =
            DecodeContext::from_root_bytes(&input, &arena, &DecodePolicy::default()).unwrap();
        let out = apply_predictor(&ctx, View::over_retained(input.as_slice()), params)
            .unwrap()
            .window();
        assert_eq!(
            out,
            vec![0x01, 0x00, 0x10, 0x00, 0x01, 0x00, 0x15, 0x00, 0x02, 0x00, 0x17, 0x01]
        );
        ctx.finish_session().unwrap();
    }

    #[test]
    fn decodes_tiff_predictor_2_for_8bit_and_16bit() {
        let input8 = [10_u8, 20, 3, 5, 1, 2];
        let params8 = PredictorParams {
            predictor: 2,
            colors: 2,
            bits_per_component: 8,
            columns: 3,
        };
        let arena = DecodeArena::new();
        let (ctx, _) =
            DecodeContext::from_root_bytes(&input8, &arena, &DecodePolicy::default()).unwrap();
        let out8 = apply_predictor(&ctx, View::over_retained(input8.as_slice()), params8)
            .unwrap()
            .window();
        assert_eq!(out8, vec![10, 20, 13, 25, 14, 27]);

        let input16 = [0x01_u8, 0x00, 0x00, 0x10, 0x00, 0x05];
        let params16 = PredictorParams {
            predictor: 2,
            colors: 1,
            bits_per_component: 16,
            columns: 3,
        };
        let out16 = apply_predictor(&ctx, View::over_retained(input16.as_slice()), params16)
            .unwrap()
            .window();
        assert_eq!(out16, vec![0x01, 0x00, 0x01, 0x10, 0x01, 0x15]);
        ctx.finish_session().unwrap();
    }
}
