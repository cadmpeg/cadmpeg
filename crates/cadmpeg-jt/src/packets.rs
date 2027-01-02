// SPDX-License-Identifier: Apache-2.0
//! Siemens JT Int32 Compressed Data Packet Mk. 2 and vertex-attribute decoders.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use cadmpeg_core::decode::{DecodeContext, View};
use cadmpeg_core::CodecError;
use cadmpeg_ir::scalar::FiniteBinary32;
use serde::{Deserialize, Serialize};
use std::cell::Cell;

/// Ordered finite endpoints of one JT binary32 quantization interval.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(try_from = "[f32; 2]", into = "[f32; 2]")]
pub struct QuantizedRange([FiniteBinary32; 2]);

impl QuantizedRange {
    /// The degenerate `[0.0, 0.0]` interval.
    pub const ZERO: Self = Self([FiniteBinary32::ZERO; 2]);

    /// Constructs a validated ordered finite range, or `None` if nonfinite or reversed.
    pub fn new(minimum: f32, maximum: f32) -> Option<Self> {
        let minimum = FiniteBinary32::new(minimum)?;
        let maximum = FiniteBinary32::new(maximum)?;
        (minimum.get() <= maximum.get()).then_some(Self([minimum, maximum]))
    }

    /// Returns the `[minimum, maximum]` endpoints.
    #[must_use]
    pub fn get(self) -> [f32; 2] {
        self.0.map(FiniteBinary32::get)
    }
}

impl TryFrom<[f32; 2]> for QuantizedRange {
    type Error = &'static str;

    fn try_from([minimum, maximum]: [f32; 2]) -> Result<Self, Self::Error> {
        Self::new(minimum, maximum).ok_or("quantized range: finite ordered endpoints required")
    }
}

impl From<QuantizedRange> for [f32; 2] {
    fn from(value: QuantizedRange) -> Self {
        value.get()
    }
}

#[derive(Debug, Clone, Copy)]
struct ProbabilityEntry {
    symbol: i32,
    occurrence_count: u32,
    value: i32,
}

struct MsbBitReader<'a> {
    bytes: &'a [u8],
    bit: usize,
}

impl<'a> MsbBitReader<'a> {
    fn new(bytes: &'a [u8]) -> Self {
        Self { bytes, bit: 0 }
    }

    fn read(&mut self, count: u8) -> Option<u32> {
        if count > 32 {
            return None;
        }
        let mut value = 0u32;
        for _ in 0..count {
            let byte = *self.bytes.get(self.bit / 8)?;
            let bit_in_byte = u32::try_from(self.bit % 8).ok()?;
            let shift = 7_u32.checked_sub(bit_in_byte)?;
            let bit = byte.checked_shr(shift)? & 1;
            value = (value << 1) | u32::from(bit);
            self.bit = self.bit.checked_add(1)?;
        }
        Some(value)
    }

    fn finish_zero_padding(self) -> Option<usize> {
        let byte_len = self.bit.div_ceil(8);
        if !self.bit.is_multiple_of(8) {
            let used = u32::try_from(self.bit % 8).ok()?;
            let last = *self.bytes.get(byte_len.checked_sub(1)?)?;
            let unused = 8_u32.checked_sub(used)?;
            let mask = 1_u8.checked_shl(unused)?.checked_sub(1)?;
            if last & mask != 0 {
                return None;
            }
        }
        Some(byte_len)
    }
}

fn read_u32(bytes: &[u8], offset: usize) -> Option<u32> {
    View::u32_le_at(bytes, offset)
}

/// Predictor mode used to reconstruct primal Int32 values from residuals.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Predictor {
    /// Lag-1 prediction after four unmodified primer values.
    Lag1,
    /// Identity prediction leaving residuals unchanged.
    Null,
}

/// One decoded vertex-attribute array with its trailing integrity hash and byte length.
#[derive(Debug, Clone, PartialEq)]
pub struct DecodedVertexArray<T> {
    /// Decoded attribute values in record order.
    pub values: Vec<T>,
    /// Trailing 32-bit hash serialized after the component packets.
    pub hash: u32,
    /// Complete byte length consumed by the array.
    pub byte_len: usize,
}

/// Unpacks residual Int32 values using the selected JT predictor.
#[must_use]
pub fn unpack_predictor(residuals: &[i32], predictor: Predictor) -> Vec<i32> {
    if predictor == Predictor::Null {
        return residuals.to_vec();
    }
    let mut values = Vec::new();
    for (index, &residual) in residuals.iter().enumerate() {
        let previous = match values.last().copied() {
            Some(value) if index >= 4 => value,
            _ => {
                values.push(residual);
                continue;
            }
        };
        // wrapping-exception: JT Int32 predictor and packet integer addition is modulo 2^32
        values.push(residual.wrapping_add(previous));
    }
    values
}

fn lossless_coordinate_component(
    exponents: &[i32],
    mantissae: &[i32],
) -> Option<Vec<FiniteBinary32>> {
    if exponents.len() != mantissae.len() {
        return None;
    }
    let mut values = Vec::new();
    for (&exponent, &mantissa) in exponents.iter().zip(mantissae) {
        let exponent = exponent.cast_unsigned() & 0x1ff;
        let mantissa = mantissa.cast_unsigned() & 0x7f_ffff;
        let value = f32::from_bits((exponent << 23) | mantissa);
        values.push(FiniteBinary32::new(value)?);
    }
    Some(values)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Sextant {
    Zero,
    One,
    Two,
    Three,
    Four,
    Five,
}

impl Sextant {
    fn from_index(index: i32) -> Option<Self> {
        match index {
            0 => Some(Self::Zero),
            1 => Some(Self::One),
            2 => Some(Self::Two),
            3 => Some(Self::Three),
            4 => Some(Self::Four),
            5 => Some(Self::Five),
            _ => None,
        }
    }

    fn from_hue_sixth(hue: f32) -> Option<Self> {
        Some(
            match cadmpeg_core::convert::truncate_f64_to_u8(f64::from(hue))? {
                0 => Self::Zero,
                1 => Self::One,
                2 => Self::Two,
                3 => Self::Three,
                4 => Self::Four,
                _ => Self::Five,
            },
        )
    }

    fn is_odd(self) -> bool {
        matches!(self, Self::One | Self::Three | Self::Five)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Octant(u32);

impl Octant {
    fn new(octant: i32) -> Option<Self> {
        u32::try_from(octant)
            .ok()
            .filter(|value| *value < 8)
            .map(Self)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct NormalBits(u8);

impl NormalBits {
    fn new(bits: u8) -> Option<Self> {
        (1..=13).contains(&bits).then_some(Self(bits))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct NormalCode {
    value: u32,
    shift: u8,
}

impl NormalCode {
    fn new(code: i32, bits: NormalBits) -> Option<Self> {
        let value = u32::try_from(code)
            .ok()
            .filter(|value| *value < (1_u32 << bits.0))?;
        Some(Self {
            value,
            shift: 13_u8.checked_sub(bits.0)?,
        })
    }

    fn index(self, parity: u32) -> Option<u32> {
        self.value
            .checked_add(parity)?
            .checked_shl(u32::from(self.shift))
    }
}

fn deering_normal(
    sextant: Sextant,
    octant: Octant,
    theta: NormalCode,
    psi: NormalCode,
) -> Option<[FiniteBinary32; 3]> {
    let theta_index = theta.index(u32::from(sextant.is_odd()))?;
    let psi_index = psi.index(0)?;
    let table_size = f64::from(1_u32 << 13);
    let maximum_psi = 0.615_479_709_f64;
    let theta_angle = (maximum_psi * (table_size - f64::from(theta_index)) / table_size)
        .tan()
        .asin();
    let psi_angle = maximum_psi * f64::from(psi_index) / table_size;
    let x = cadmpeg_core::convert::f32_from_f64(psi_angle.cos() * theta_angle.cos())?;
    let y = cadmpeg_core::convert::f32_from_f64(psi_angle.sin())?;
    let z = cadmpeg_core::convert::f32_from_f64(psi_angle.cos() * theta_angle.sin())?;
    let mut result = match sextant {
        Sextant::Zero => [x, y, z],
        Sextant::One => [z, y, x],
        Sextant::Two => [y, z, x],
        Sextant::Three => [y, x, z],
        Sextant::Four => [z, x, y],
        Sextant::Five => [x, z, y],
    };
    for (component, bit) in [4, 2, 1].into_iter().enumerate() {
        if octant.0 & bit == 0 {
            result[component] = -result[component];
        }
    }
    Some([
        FiniteBinary32::new(result[0])?,
        FiniteBinary32::new(result[1])?,
        FiniteBinary32::new(result[2])?,
    ])
}

fn decode_lossless_components(
    ctx: &DecodeContext<'_>,
    work_bound: &ArithmeticWorkBound,
    bytes: &[u8],
    cursor: &mut usize,
    count: usize,
    component_count: usize,
    predictor: Predictor,
) -> Result<Option<Vec<Vec<FiniteBinary32>>>, CodecError> {
    let mut components = Vec::new();
    for _ in 0..component_count {
        let Some((exponents, exponent_len)) =
            decode_int32_cdp2(ctx, work_bound, bytes.get(*cursor..).unwrap_or_default())?
        else {
            return Ok(None);
        };
        let Some(next) = cursor.checked_add(exponent_len) else {
            return Ok(None);
        };
        *cursor = next;
        let Some((mantissae, mantissa_len)) =
            decode_int32_cdp2(ctx, work_bound, bytes.get(*cursor..).unwrap_or_default())?
        else {
            return Ok(None);
        };
        let Some(next) = cursor.checked_add(mantissa_len) else {
            return Ok(None);
        };
        *cursor = next;
        if exponents.len() != count || mantissae.len() != count {
            return Ok(None);
        }
        let exponents = unpack_predictor(&exponents, predictor);
        let mantissae = unpack_predictor(&mantissae, predictor);
        let Some(component) = lossless_coordinate_component(&exponents, &mantissae) else {
            return Ok(None);
        };
        components.push(component);
    }
    Ok(Some(components))
}

/// Decodes a JT 9 compressed vertex-normal array (lossless or Deering-quantized).
pub fn decode_vertex_normals(
    ctx: &DecodeContext<'_>,
    work_bound: &ArithmeticWorkBound,
    bytes: &[u8],
    expected_count: usize,
    expected_bits: u8,
) -> Result<Option<DecodedVertexArray<[FiniteBinary32; 3]>>, CodecError> {
    let decoded: Option<Result<_, CodecError>> = (|| {
        let count = usize::try_from(read_u32(bytes, 0)?).ok()?;
        if count != expected_count || *bytes.get(4)? != 3 || *bytes.get(5)? != expected_bits {
            return None;
        }
        let mut cursor = 6usize;
        let normals = if expected_bits == 0 {
            let components = propagate_resource!(decode_lossless_components(
                ctx,
                work_bound,
                bytes,
                &mut cursor,
                count,
                3,
                Predictor::Null,
            ))?;
            let mut normals = Vec::new();
            for ((x, y), z) in components[0].iter().zip(&components[1]).zip(&components[2]) {
                normals.push([*x, *y, *z]);
            }
            normals
        } else {
            let mut codes = Vec::new();
            for _ in 0..4 {
                let (values, byte_len) =
                    propagate_resource!(decode_int32_cdp2(ctx, work_bound, bytes.get(cursor..)?))?;
                cursor = cursor.checked_add(byte_len)?;
                if values.len() != count {
                    return None;
                }
                codes.push(values);
            }
            let bits = NormalBits::new(expected_bits)?;
            let mut normals = Vec::new();
            for (((sextant, octant), theta), psi) in
                codes[0].iter().zip(&codes[1]).zip(&codes[2]).zip(&codes[3])
            {
                normals.push(deering_normal(
                    Sextant::from_index(*sextant)?,
                    Octant::new(*octant)?,
                    NormalCode::new(*theta, bits)?,
                    NormalCode::new(*psi, bits)?,
                )?);
            }
            normals
        };
        let hash = read_u32(bytes, cursor)?;
        cursor = cursor.checked_add(4)?;
        Some(Ok(DecodedVertexArray {
            values: normals,
            hash,
            byte_len: cursor,
        }))
    })();
    decoded.transpose()
}

/// Decodes one JT 9 compressed vertex texture-coordinate channel.
pub fn decode_vertex_texture_coordinates(
    ctx: &DecodeContext<'_>,
    work_bound: &ArithmeticWorkBound,
    bytes: &[u8],
    expected_count: usize,
    expected_bits: u8,
) -> Result<Option<DecodedVertexArray<Vec<FiniteBinary32>>>, CodecError> {
    let decoded: Option<Result<_, CodecError>> = (|| {
        let count = usize::try_from(read_u32(bytes, 0)?).ok()?;
        let component_count = usize::from(*bytes.get(4)?);
        if count != expected_count
            || !(1..=4).contains(&component_count)
            || *bytes.get(5)? != expected_bits
            || expected_bits > 24
        {
            return None;
        }
        let mut cursor = 6usize;
        let mut components = Vec::new();
        if expected_bits == 0 {
            components = propagate_resource!(decode_lossless_components(
                ctx,
                work_bound,
                bytes,
                &mut cursor,
                count,
                component_count,
                Predictor::Null,
            ))?;
        } else {
            let mut ranges = Vec::new();
            for _ in 0..component_count {
                let mut header = View::over_retained(bytes.get(cursor..)?);
                let minimum = header.f32_le()?;
                let maximum = header.f32_le()?;
                let bits = header.u8()?;
                if bits != expected_bits {
                    return None;
                }
                ranges.push(QuantizedRange::new(minimum, maximum)?);
                cursor = cursor.checked_add(9)?;
            }
            for range in ranges {
                let (residuals, byte_len) =
                    propagate_resource!(decode_int32_cdp2(ctx, work_bound, bytes.get(cursor..)?))?;
                cursor = cursor.checked_add(byte_len)?;
                if residuals.len() != count {
                    return None;
                }
                let mut component = Vec::new();
                for code in unpack_predictor(&residuals, Predictor::Lag1)
                    .iter()
                    .copied()
                {
                    component.push(dequantize_uniform(
                        u32::try_from(code).ok()?,
                        range,
                        expected_bits,
                    )?);
                }
                components.push(component);
            }
        }
        let hash = read_u32(bytes, cursor)?;
        cursor = cursor.checked_add(4)?;
        let mut values = Vec::new();
        for index in 0..count {
            let mut value = Vec::new();
            for component in 0..component_count {
                value.push(components.get(component)?.get(index).copied()?);
            }
            values.push(value);
        }
        Some(Ok(DecodedVertexArray {
            values,
            hash,
            byte_len: cursor,
        }))
    })();
    decoded.transpose()
}

/// Decodes a JT 9 compressed vertex-color array (lossless, quantized RGB, or quantized HSV).
pub fn decode_vertex_colors(
    ctx: &DecodeContext<'_>,
    work_bound: &ArithmeticWorkBound,
    bytes: &[u8],
    expected_count: usize,
    expected_bits: u8,
) -> Result<Option<DecodedVertexArray<[FiniteBinary32; 4]>>, CodecError> {
    let decoded: Option<Result<_, CodecError>> = (|| {
        let count = usize::try_from(read_u32(bytes, 0)?).ok()?;
        let component_count = usize::from(*bytes.get(4)?);
        if count != expected_count
            || !matches!(component_count, 3 | 4)
            || *bytes.get(5)? != expected_bits
            || expected_bits > 8
        {
            return None;
        }
        let mut cursor = 6usize;
        let colors = if expected_bits == 0 {
            let components = propagate_resource!(decode_lossless_components(
                ctx,
                work_bound,
                bytes,
                &mut cursor,
                count,
                component_count,
                Predictor::Lag1,
            ))?;
            let mut colors = Vec::new();
            for index in 0..count {
                colors.push([
                    *components.first()?.get(index)?,
                    *components.get(1)?.get(index)?,
                    *components.get(2)?.get(index)?,
                    components
                        .get(3)
                        .and_then(|component| component.get(index))
                        .copied()
                        .unwrap_or(FiniteBinary32::ONE),
                ]);
            }
            colors
        } else {
            let hsv = match *bytes.get(cursor)? {
                0 => false,
                1 => true,
                _ => return None,
            };
            cursor = cursor.checked_add(1)?;
            let mut ranges = Vec::new();
            let mut component_bits = Vec::new();
            if hsv {
                for range in [[0.0, 6.0], [0.0, 1.0], [0.0, 1.0], [0.0, 1.0]] {
                    let bits = *bytes.get(cursor)?;
                    if bits == 0 || bits > 8 {
                        return None;
                    }
                    ranges.push(QuantizedRange::new(range[0], range[1])?);
                    component_bits.push(bits);
                    cursor = cursor.checked_add(1)?;
                }
            } else {
                for _ in 0..4 {
                    let mut header = View::over_retained(bytes.get(cursor..)?);
                    let minimum = header.f32_le()?;
                    let maximum = header.f32_le()?;
                    let bits = header.u8()?;
                    if bits == 0 || bits > 8 {
                        return None;
                    }
                    ranges.push(QuantizedRange::new(minimum, maximum)?);
                    component_bits.push(bits);
                    cursor = cursor.checked_add(9)?;
                }
            }
            let mut components = Vec::new();
            for component in 0..4 {
                let (residuals, byte_len) =
                    propagate_resource!(decode_int32_cdp2(ctx, work_bound, bytes.get(cursor..)?))?;
                cursor = cursor.checked_add(byte_len)?;
                if residuals.len() != count {
                    return None;
                }
                let mut values = Vec::new();
                for code in unpack_predictor(&residuals, Predictor::Lag1)
                    .iter()
                    .copied()
                {
                    values.push(dequantize_uniform(
                        u32::try_from(code).ok()?,
                        *ranges.get(component)?,
                        *component_bits.get(component)?,
                    )?);
                }
                components.push(values);
            }
            let mut colors = Vec::new();
            for index in 0..count {
                let first = *components.first()?.get(index)?;
                let second = *components.get(1)?.get(index)?;
                let third = *components.get(2)?.get(index)?;
                let alpha = *components.get(3)?.get(index)?;
                if hsv {
                    let [red, green, blue] = hsv_to_rgb(first, second, third)?;
                    colors.push([red, green, blue, alpha]);
                } else {
                    colors.push([first, second, third, alpha]);
                }
            }
            colors
        };
        let hash = read_u32(bytes, cursor)?;
        cursor = cursor.checked_add(4)?;
        Some(Ok(DecodedVertexArray {
            values: colors,
            hash,
            byte_len: cursor,
        }))
    })();
    decoded.transpose()
}

fn hsv_to_rgb(
    hue: FiniteBinary32,
    saturation: FiniteBinary32,
    value: FiniteBinary32,
) -> Option<[FiniteBinary32; 3]> {
    let hue = hue.get().rem_euclid(6.0);
    let chroma = value.get() * saturation.get();
    let intermediate = chroma * (1.0 - (hue.rem_euclid(2.0) - 1.0).abs());
    let minimum = value.get() - chroma;
    let [red, green, blue] = match Sextant::from_hue_sixth(hue)? {
        Sextant::Zero => [chroma, intermediate, 0.0],
        Sextant::One => [intermediate, chroma, 0.0],
        Sextant::Two => [0.0, chroma, intermediate],
        Sextant::Three => [0.0, intermediate, chroma],
        Sextant::Four => [intermediate, 0.0, chroma],
        Sextant::Five => [chroma, 0.0, intermediate],
    };
    Some([
        FiniteBinary32::new(red + minimum)?,
        FiniteBinary32::new(green + minimum)?,
        FiniteBinary32::new(blue + minimum)?,
    ])
}

/// Decodes a JT 9 compressed vertex-flag array.
pub fn decode_vertex_flags(
    ctx: &DecodeContext<'_>,
    work_bound: &ArithmeticWorkBound,
    bytes: &[u8],
    expected_count: usize,
) -> Result<Option<(Vec<u32>, usize)>, CodecError> {
    let decoded: Option<Result<_, CodecError>> = (|| {
        let count = usize::try_from(read_u32(bytes, 0)?).ok()?;
        if count != expected_count {
            return None;
        }
        let (values, byte_len) =
            propagate_resource!(decode_int32_cdp2(ctx, work_bound, bytes.get(4..)?))?;
        if values.len() != count {
            return None;
        }
        let mut flags = Vec::new();
        for value in values.iter().copied() {
            flags.push(u32::try_from(value).ok().filter(|value| *value <= 1)?);
        }
        Some(Ok((flags, 4usize.checked_add(byte_len)?)))
    })();
    decoded.transpose()
}

fn dequantize_uniform(code: u32, range: QuantizedRange, bits: u8) -> Option<FiniteBinary32> {
    if bits == 0 || bits > 32 {
        return None;
    }
    let range = range.get();
    let maximum_code = if bits == 32 {
        u32::MAX
    } else {
        1_u32.checked_shl(u32::from(bits))?.checked_sub(1)?
    };
    if code > maximum_code {
        return None;
    }
    let step = (f64::from(range[1]) - f64::from(range[0])) / f64::from(maximum_code);
    let value =
        cadmpeg_core::convert::f32_from_f64(f64::from(range[0]) + (f64::from(code) - 0.5) * step)?;
    FiniteBinary32::new(value)
}

/// Decodes a JT 9 compressed vertex-coordinate array (lossless or uniformly quantized).
pub fn decode_vertex_coordinates(
    ctx: &DecodeContext<'_>,
    work_bound: &ArithmeticWorkBound,
    bytes: &[u8],
    vertex_count: usize,
    ranges: [QuantizedRange; 3],
    quantization_bits: [u8; 3],
) -> Result<Option<DecodedVertexArray<[FiniteBinary32; 3]>>, CodecError> {
    let decoded: Option<Result<_, CodecError>> = (|| {
        let mut cursor = 0usize;
        let mut components = Vec::new();
        for component in 0..3 {
            if quantization_bits[component] == 0 {
                let mut decoded = propagate_resource!(decode_lossless_components(
                    ctx,
                    work_bound,
                    bytes,
                    &mut cursor,
                    vertex_count,
                    1,
                    Predictor::Lag1,
                ))?;
                components.push(decoded.pop()?);
            } else {
                let (residuals, byte_len) =
                    propagate_resource!(decode_int32_cdp2(ctx, work_bound, bytes.get(cursor..)?))?;
                cursor = cursor.checked_add(byte_len)?;
                if residuals.len() != vertex_count {
                    return None;
                }
                let mut values = Vec::new();
                for code in unpack_predictor(&residuals, Predictor::Lag1)
                    .iter()
                    .copied()
                {
                    values.push(dequantize_uniform(
                        u32::try_from(code).ok()?,
                        ranges[component],
                        quantization_bits[component],
                    )?);
                }
                components.push(values);
            }
        }
        let coordinate_hash = read_u32(bytes, cursor)?;
        cursor = cursor.checked_add(4)?;
        let mut points = Vec::new();
        for index in 0..vertex_count {
            points.push([
                *components.first()?.get(index)?,
                *components.get(1)?.get(index)?,
                *components.get(2)?.get(index)?,
            ]);
        }
        Some(Ok(DecodedVertexArray {
            values: points,
            hash: coordinate_hash,
            byte_len: cursor,
        }))
    })();
    decoded.transpose()
}

/// Frames one Int32 Compressed Data Packet Mk. 2, returning `(value_count, codec, byte_len)`.
pub fn frame_int32_cdp2(
    ctx: &DecodeContext<'_>,
    work_bound: &ArithmeticWorkBound,
    bytes: &[u8],
) -> Result<Option<(u32, u8, usize)>, CodecError> {
    Ok(int32_cdp2(ctx, work_bound, bytes, false)?
        .map(|(value_count, codec, _, byte_len)| (value_count, codec, byte_len)))
}

fn parse_probability_context(bytes: &[u8]) -> Option<(Vec<ProbabilityEntry>, usize)> {
    let entry_count = usize::from(View::u16_be_at(bytes, 0)?);
    let mut bits = MsbBitReader::new(bytes.get(2..)?);
    let symbol_bits = u8::try_from(bits.read(6)?).ok()?;
    let occurrence_bits = u8::try_from(bits.read(6)?).ok()?;
    let value_bits = u8::try_from(bits.read(6)?).ok()?;
    let minimum = bits.read(32)?.cast_signed();
    if symbol_bits > 32 || occurrence_bits > 32 || value_bits > 32 {
        return None;
    }
    let entry_bits = usize::from(symbol_bits)
        .checked_add(usize::from(occurrence_bits))?
        .checked_add(usize::from(value_bits))?;
    let available_bits = bytes
        .get(2..)?
        .len()
        .checked_mul(8)?
        .checked_sub(bits.bit)?;
    let max_entries = available_bits.checked_div(entry_bits)?;
    (entry_count <= max_entries).then_some(())?;
    let mut entries = Vec::new();
    for _ in 0..entry_count {
        let symbol = i32::try_from(i64::from(bits.read(symbol_bits)?).checked_sub(2)?).ok()?;
        let occurrence_count = bits.read(occurrence_bits)?;
        // wrapping-exception: JT Int32 predictor and packet integer addition is modulo 2^32
        let value = (bits.read(value_bits)?.cast_signed()).wrapping_add(minimum);
        entries.push(ProbabilityEntry {
            symbol,
            occurrence_count,
            value,
        });
    }
    let bit_bytes = bits.finish_zero_padding()?;
    Some((entries, 2_usize.checked_add(bit_bytes)?))
}

struct CodeBits<'a> {
    words: &'a [u8],
    bit_len: usize,
    bit: usize,
}

impl CodeBits<'_> {
    fn read(&mut self, count: u8) -> Option<u32> {
        if count > 32 {
            return None;
        }
        let end = self.bit.checked_add(usize::from(count))?;
        if end > self.bit_len {
            return None;
        }
        let mut value = 0;
        for _ in 0..count {
            value = (value << 1) | u32::from(self.next()?);
        }
        Some(value)
    }

    fn read_signed(&mut self, count: u8) -> Option<i32> {
        let raw = self.read(count)?;
        Some(match count {
            0 => 0,
            32 => raw.cast_signed(),
            _ => {
                let shift = 32_u32.checked_sub(u32::from(count))?;
                raw.checked_shl(shift)?.cast_signed().checked_shr(shift)?
            }
        })
    }

    fn next(&mut self) -> Option<u16> {
        if self.bit >= self.bit_len {
            return None;
        }
        let word_index = self.bit / 32;
        let bit_index = u32::try_from(self.bit % 32).ok()?;
        let offset = word_index.checked_mul(4)?;
        let word = View::u32_le_at(self.words, offset)?;
        self.bit = self.bit.checked_add(1)?;
        let shift = 31_u32.checked_sub(bit_index)?;
        u16::try_from(word.checked_shr(shift)? & 1).ok()
    }
}

// resource-cap: MAX_ARITHMETIC_VALUES = 2
const MAX_ARITHMETIC_VALUES: usize = 1_000_000;
/// Maximum `entries.len() * value_count` product permitted for one arithmetic packet.
// resource-cap: MAX_ARITHMETIC_WORK = 4
pub const MAX_ARITHMETIC_WORK: usize = 64_000_000;

/// Sticky flag recording whether any JT arithmetic packet hit [`MAX_ARITHMETIC_WORK`].
#[derive(Debug, Default)]
pub struct ArithmeticWorkBound(Cell<bool>);

impl ArithmeticWorkBound {
    /// Returns `true` when at least one arithmetic packet exceeded [`MAX_ARITHMETIC_WORK`].
    #[must_use]
    pub fn reached(&self) -> bool {
        self.0.get()
    }

    /// Propagates a reached state from `probe` into `self`.
    pub fn include(&self, probe: &Self) {
        if probe.reached() {
            self.0.set(true);
        }
    }
}

fn decode_arithmetic(
    code_words: &[u8],
    code_bit_len: usize,
    value_count: usize,
    entries: &[ProbabilityEntry],
    work_bound: &ArithmeticWorkBound,
) -> Option<Vec<Option<i32>>> {
    // Arithmetic symbols can consume zero code bits, so the stream length puts
    // no floor under `value_count`; an absolute cap bounds the allocation and
    // the per-value decode work instead.
    if value_count > MAX_ARITHMETIC_VALUES {
        return None;
    }
    let within_work = entries
        .len()
        .checked_mul(value_count)
        .is_some_and(|work| work <= MAX_ARITHMETIC_WORK);
    if !within_work {
        work_bound.0.set(true);
        return None;
    }
    let total: u32 = entries
        .iter()
        .try_fold(0u32, |sum, entry| sum.checked_add(entry.occurrence_count))?;
    if total == 0 || total > u32::from(u16::MAX) {
        return None;
    }
    let mut sum = 0u32;
    let mut ends = Vec::new();
    ends.try_reserve_exact(entries.len()).ok()?;
    for entry in entries {
        sum = sum.checked_add(entry.occurrence_count)?;
        ends.push(sum);
    }
    let mut bits = CodeBits {
        words: code_words,
        bit_len: code_bit_len,
        bit: 0,
    };
    let mut code = 0u16;
    for _ in 0..16 {
        code = (code << 1) | bits.next()?;
    }
    let mut low = 0u16;
    let mut high = u16::MAX;
    let mut values = Vec::new();
    for _ in 0..value_count {
        let range = u32::from(high.checked_sub(low)?).checked_add(1)?;
        let scaled = u32::from(code.checked_sub(low)?)
            .checked_add(1)?
            .checked_mul(total)?
            .checked_sub(1)?
            .checked_div(range)?;
        let index = ends.partition_point(|&end| end <= scaled);
        let entry = entries.get(index)?;
        let entry_high = *ends.get(index)?;
        let cumulative = entry_high.checked_sub(entry.occurrence_count)?;
        let high_offset = range
            .checked_mul(entry_high)?
            .checked_div(total)?
            .checked_sub(1)?;
        let low_offset = range.checked_mul(cumulative)?.checked_div(total)?;
        high = low.checked_add(u16::try_from(high_offset).ok()?)?;
        low = low.checked_add(u16::try_from(low_offset).ok()?)?;
        loop {
            if ((high ^ low) & 0x8000) == 0 {
            } else if low & 0x4000 != 0 && high & 0x4000 == 0 {
                code ^= 0x4000;
                low &= 0x3fff;
                high |= 0x4000;
            } else {
                break;
            }
            // wrapping-exception: JT arithmetic normalization uses a sixteen-bit code register
            low = low.wrapping_shl(1);
            // wrapping-exception: JT arithmetic normalization uses a sixteen-bit code register
            high = high.wrapping_shl(1) | 1;
            // wrapping-exception: JT arithmetic normalization uses a sixteen-bit code register
            code = code.wrapping_shl(1) | bits.next()?;
        }
        values.push(if entry.symbol == -2 {
            None
        } else {
            Some(entry.value)
        });
    }
    Some(values)
}

fn decode_bitlength(
    code_words: &[u8],
    code_bit_len: usize,
    value_count: usize,
) -> Option<Vec<i32>> {
    let mut bits = CodeBits {
        words: code_words,
        bit_len: code_bit_len,
        bit: 0,
    };
    let value_count = cadmpeg_core::decode::bounded_len(
        cadmpeg_core::decode::u64_from_index(value_count),
        1,
        MAX_ARITHMETIC_VALUES,
    )?;
    let mut values = Vec::new();
    if bits.read(1)? == 0 {
        let minimum_bits = u8::try_from(bits.read(6)?).ok()?;
        let maximum_bits = u8::try_from(bits.read(6)?).ok()?;
        if minimum_bits > 32 || maximum_bits > 32 {
            return None;
        }
        let minimum = bits.read_signed(minimum_bits)?;
        let maximum = bits.read_signed(maximum_bits)?;
        if maximum < minimum {
            return None;
        }
        let span = u32::try_from(i64::from(maximum).checked_sub(i64::from(minimum))?).ok()?;
        let width = if span == 0 {
            0
        } else {
            u8::try_from(u32::BITS.checked_sub(span.leading_zeros())?).ok()?
        };
        for _ in 0..value_count {
            let code = bits.read(width)?;
            let value = i64::from(minimum).checked_add(i64::from(code))?;
            if value > i64::from(maximum) {
                return None;
            }
            values.push(i32::try_from(value).ok()?);
        }
    } else {
        let mean = bits.read_signed(32)?;
        let delta_bits = u8::try_from(bits.read(3)?).ok()?;
        let run_bits = u8::try_from(bits.read(3)?).ok()?;
        if delta_bits == 0 || run_bits == 0 {
            return None;
        }
        let delta_shift = u32::from(delta_bits.checked_sub(1)?);
        let half_delta = 1_i32.checked_shl(delta_shift)?;
        let minimum_delta = half_delta.checked_neg()?;
        let maximum_delta = half_delta.checked_sub(1)?;
        let mut width = 0i32;
        while values.len() < value_count {
            loop {
                let delta = bits.read_signed(delta_bits)?;
                width = width.checked_add(delta)?;
                if !(0..=32).contains(&width) {
                    return None;
                }
                if delta != minimum_delta && delta != maximum_delta {
                    break;
                }
            }
            let run = usize::try_from(bits.read(run_bits)?).ok()?;
            if run == 0 || values.len().checked_add(run)? > value_count {
                return None;
            }
            for _ in 0..run {
                // wrapping-exception: JT Int32 predictor and packet integer addition is modulo 2^32
                values.push(mean.wrapping_add(bits.read_signed(u8::try_from(width).ok()?)?));
            }
        }
    }
    (bits.bit == code_bit_len).then_some(values)
}

/// Decodes one Int32 Compressed Data Packet Mk. 2, returning `(values, byte_len)`.
pub fn decode_int32_cdp2(
    ctx: &DecodeContext<'_>,
    work_bound: &ArithmeticWorkBound,
    bytes: &[u8],
) -> Result<Option<(Vec<i32>, usize)>, CodecError> {
    Ok(
        int32_cdp2(ctx, work_bound, bytes, true)?
            .map(|(_, _, values, byte_len)| (values, byte_len)),
    )
}

type Cdp2Packet = (u32, u8, Vec<i32>, usize);

fn int32_cdp2(
    ctx: &DecodeContext<'_>,
    work_bound: &ArithmeticWorkBound,
    bytes: &[u8],
    decode_values: bool,
) -> Result<Option<Cdp2Packet>, CodecError> {
    let decoded: Option<Result<_, CodecError>> = (|| {
        let _depth = propagate_resource!(ctx.enter_nested(if decode_values {
            "decode JT integer packet"
        } else {
            "frame JT integer packet"
        }));
        let raw_count = read_u32(bytes, 0)?;
        let value_count = usize::try_from(raw_count).ok()?;
        if value_count > MAX_ARITHMETIC_VALUES {
            return None;
        }
        if value_count == 0 {
            return Some(Ok((0, 0, Vec::new(), 4)));
        }
        let &codec = bytes.get(4)?;
        if codec == 4 {
            let &chop_bits = bytes.get(5)?;
            if chop_bits == 0 {
                let (nested_count, _, values, nested_len) = propagate_resource!(int32_cdp2(
                    ctx,
                    work_bound,
                    bytes.get(6..)?,
                    decode_values,
                ))?;
                return (nested_count == raw_count).then_some(Ok((
                    raw_count,
                    codec,
                    values,
                    6_usize.checked_add(nested_len)?,
                )));
            }
            let bias = read_u32(bytes, 6)?.cast_signed();
            let &span_bits = bytes.get(10)?;
            if chop_bits > span_bits || span_bits > 32 {
                return None;
            }
            let (msb_count, _, msb, msb_len) =
                propagate_resource!(int32_cdp2(ctx, work_bound, bytes.get(11..)?, decode_values,))?;
            let lsb_start = 11_usize.checked_add(msb_len)?;
            let (lsb_count, _, lsb, lsb_len) = propagate_resource!(int32_cdp2(
                ctx,
                work_bound,
                bytes.get(lsb_start..)?,
                decode_values,
            ))?;
            if msb_count != raw_count || lsb_count != raw_count {
                return None;
            }
            let packet_len = lsb_start.checked_add(lsb_len)?;
            if !decode_values {
                return Some(Ok((raw_count, codec, Vec::new(), packet_len)));
            }
            let shift = span_bits.checked_sub(chop_bits)?;
            let low_mask = if shift == 32 {
                u32::MAX
            } else {
                1_u32.checked_shl(u32::from(shift))?.checked_sub(1)?
            };
            if lsb.iter().any(|value| {
                u32::try_from(*value)
                    .ok()
                    .is_none_or(|value| value > low_mask)
            }) {
                return None;
            }
            let mut values = Vec::new();
            for (high, low) in msb.iter().copied().zip(lsb.iter().copied()) {
                let high = high.checked_shl(u32::from(shift))?;
                // wrapping-exception: JT chopped Int32 symbols add bias modulo 2^32
                values.push((low | high).wrapping_add(bias));
            }
            return Some(Ok((raw_count, codec, values, packet_len)));
        }
        if !matches!(codec, 1 | 3) {
            return None;
        }
        let code_bit_len = usize::try_from(read_u32(bytes, 5)?).ok()?;
        let code_byte_len = code_bit_len.div_ceil(32).checked_mul(4)?;
        let mut cursor = 9_usize.checked_add(code_byte_len)?;
        let code_words = bytes.get(9..cursor)?;
        if codec == 1 {
            let values = if decode_values {
                decode_bitlength(code_words, code_bit_len, value_count)?
            } else {
                Vec::new()
            };
            return Some(Ok((raw_count, codec, values, cursor)));
        }
        let (entries, context_len) = parse_probability_context(bytes.get(cursor..)?)?;
        cursor = cursor.checked_add(context_len)?;
        let symbols =
            decode_arithmetic(code_words, code_bit_len, value_count, &entries, work_bound)?;
        let escape_count = symbols.iter().filter(|value| value.is_none()).count();
        let (oob_count, _, out_of_band, oob_len) = propagate_resource!(int32_cdp2(
            ctx,
            work_bound,
            bytes.get(cursor..)?,
            decode_values,
        ))?;
        if usize::try_from(oob_count).ok()? != escape_count {
            return None;
        }
        cursor = cursor.checked_add(oob_len)?;
        if !decode_values {
            return Some(Ok((raw_count, codec, Vec::new(), cursor)));
        }
        let mut out_of_band = out_of_band.iter().copied();
        let mut values = Vec::new();
        for value in symbols.iter().copied() {
            values.push(value.or_else(|| out_of_band.next())?);
        }
        Some(Ok((raw_count, codec, values, cursor)))
    })();
    decoded.transpose()
}

#[cfg(test)]
mod tests;
