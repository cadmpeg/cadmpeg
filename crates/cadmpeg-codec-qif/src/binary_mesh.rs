// SPDX-License-Identifier: Apache-2.0
//! Bounded pure-Rust base64 decoding and ISO 23952 binary mesh array parsing
//! (`<VerticesBinary>`, `<NormalsBinary>`, `<TrianglesBinary>`).
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]
#![cfg_attr(not(test), deny(clippy::disallowed_methods))]
#![cfg_attr(not(test), deny(clippy::indexing_slicing))]

use cadmpeg_core::decode::{View, WorkBudget};
use roxmltree::Node;

// resource-cap: MAX_BINARY_BASE64_BYTES = 2
pub(crate) const MAX_BINARY_BASE64_BYTES: usize = 128 * 1024 * 1024;

// resource-cap: MAX_BINARY_DECODED_BYTES = 2
pub(crate) const MAX_BINARY_DECODED_BYTES: usize = 96 * 1024 * 1024;

// resource-cap: MAX_BINARY_MESH_VERTICES = 4
pub(crate) const MAX_BINARY_MESH_VERTICES: usize = 1_000_000;

// resource-cap: MAX_BINARY_MESH_TRIANGLES = 4
pub(crate) const MAX_BINARY_MESH_TRIANGLES: usize = 2_000_000;

// resource-cap: MAX_BINARY_WORK_UNITS = 4
pub(crate) const MAX_BINARY_WORK_UNITS: usize = 160 * 1024 * 1024;

const NORMAL_ZERO_LEN_EPS: f64 = 1.0e-12;

/// Outcome of decoding a binary vector array (`<VerticesBinary>` or `<NormalsBinary>`).
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum BinaryVec3Outcome {
    Decoded(Vec<[f64; 3]>),
    Pending(String),
    Invalid(String),
    Capped,
}

/// Outcome of decoding a binary triangle index array (`<TrianglesBinary>`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum BinaryTriOutcome {
    Decoded(Vec<[u32; 3]>),
    Pending(String),
    Invalid(String),
    Capped,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum FloatWidth {
    F32,
    F64,
}

impl FloatWidth {
    const fn byte_len(self) -> usize {
        match self {
            Self::F32 => 4,
            Self::F64 => 8,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum IndexWidth {
    U16,
    U32,
    U64,
}

impl IndexWidth {
    const fn byte_len(self) -> usize {
        match self {
            Self::U16 => 2,
            Self::U32 => 4,
            Self::U64 => 8,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Base64Error {
    TooLarge,
    BudgetExhausted,
    InvalidCharacter,
    InvalidPadding,
    InvalidLength,
}

/// Decodes `<VerticesBinary>` into finite 3D coordinates (unscaled document units).
pub(crate) fn parse_vertices_binary(node: Node<'_, '_>, budget: &WorkBudget) -> BinaryVec3Outcome {
    parse_vec3_binary(node, false, budget)
}

/// Decodes `<NormalsBinary>` into normalized unit 3D vectors.
pub(crate) fn parse_normals_binary(node: Node<'_, '_>, budget: &WorkBudget) -> BinaryVec3Outcome {
    parse_vec3_binary(node, true, budget)
}

/// Decodes `<TrianglesBinary>` into 3-index triangle tuples.
pub(crate) fn parse_triangles_binary(node: Node<'_, '_>, budget: &WorkBudget) -> BinaryTriOutcome {
    let tag = node.tag_name().name();
    let count_attr = match parse_count_attr(node) {
        Ok(value) => value,
        Err(msg) => return BinaryTriOutcome::Invalid(format!("{tag}: {msg}")),
    };
    if let Some(count) = count_attr {
        if count > MAX_BINARY_MESH_TRIANGLES {
            return BinaryTriOutcome::Capped;
        }
    }

    let explicit_width = match resolve_index_width(node) {
        Ok(width) => width,
        Err(msg) => return BinaryTriOutcome::Pending(format!("{tag}: {msg}")),
    };

    let raw_text = node.text().unwrap_or("");
    let bytes = match decode_base64_bounded(raw_text, budget) {
        Ok(bytes) => bytes,
        Err(Base64Error::TooLarge | Base64Error::BudgetExhausted) => {
            return BinaryTriOutcome::Capped;
        }
        Err(Base64Error::InvalidCharacter) => {
            return BinaryTriOutcome::Invalid(format!("{tag}: invalid base64 character"));
        }
        Err(Base64Error::InvalidPadding) => {
            return BinaryTriOutcome::Invalid(format!("{tag}: invalid base64 padding"));
        }
        Err(Base64Error::InvalidLength) => {
            return BinaryTriOutcome::Invalid(format!("{tag}: invalid base64 length"));
        }
    };

    let (width, count) = match (explicit_width, count_attr) {
        (Some(w), Some(c)) => {
            let Some(expected) = c.checked_mul(3).and_then(|n| n.checked_mul(w.byte_len())) else {
                return BinaryTriOutcome::Capped;
            };
            if bytes.len() != expected {
                return BinaryTriOutcome::Invalid(format!(
                    "{tag}: decoded byte length ({}) does not match count={c} ({expected} bytes)",
                    bytes.len()
                ));
            }
            (w, c)
        }
        (None, Some(c)) => {
            if c == 0 && bytes.is_empty() {
                return BinaryTriOutcome::Decoded(Vec::new());
            }
            let Some(tri_scalars) = c.checked_mul(3) else {
                return BinaryTriOutcome::Capped;
            };
            let matched = [IndexWidth::U16, IndexWidth::U32, IndexWidth::U64]
                .into_iter()
                .find(|w| tri_scalars.checked_mul(w.byte_len()) == Some(bytes.len()));
            let Some(w) = matched else {
                return BinaryTriOutcome::Invalid(format!(
                    "{tag}: decoded byte length ({}) does not match count={c} for u16/u32/u64 LE indices",
                    bytes.len()
                ));
            };
            (w, c)
        }
        (Some(w), None) => {
            if bytes.is_empty() {
                return BinaryTriOutcome::Decoded(Vec::new());
            }
            let Some(stride) = w.byte_len().checked_mul(3) else {
                return BinaryTriOutcome::Capped;
            };
            if bytes.len().checked_rem(stride) != Some(0) {
                return BinaryTriOutcome::Invalid(format!(
                    "{tag}: decoded byte length ({}) is not divisible by triangle stride ({stride})",
                    bytes.len()
                ));
            }
            let Some(c) = bytes.len().checked_div(stride) else {
                return BinaryTriOutcome::Capped;
            };
            if c > MAX_BINARY_MESH_TRIANGLES {
                return BinaryTriOutcome::Capped;
            }
            (w, c)
        }
        (None, None) => {
            return BinaryTriOutcome::Pending(format!(
                "{tag}: missing count and elementType/sizeBit attributes"
            ));
        }
    };

    if !budget.charge_by(count) {
        return BinaryTriOutcome::Capped;
    }

    let Some(stride) = width.byte_len().checked_mul(3) else {
        return BinaryTriOutcome::Capped;
    };
    let mut out = Vec::new();
    for chunk in bytes.chunks_exact(stride) {
        let Some(tri) = decode_triangle(chunk, width) else {
            return BinaryTriOutcome::Invalid(format!(
                "{tag}: triangle index exceeds u32 range or chunk is malformed"
            ));
        };
        out.push(tri);
    }
    BinaryTriOutcome::Decoded(out)
}

fn parse_vec3_binary(
    node: Node<'_, '_>,
    normalize: bool,
    budget: &WorkBudget,
) -> BinaryVec3Outcome {
    let tag = node.tag_name().name();
    let count_attr = match parse_count_attr(node) {
        Ok(value) => value,
        Err(msg) => return BinaryVec3Outcome::Invalid(format!("{tag}: {msg}")),
    };
    if let Some(count) = count_attr {
        if count > MAX_BINARY_MESH_VERTICES {
            return BinaryVec3Outcome::Capped;
        }
    }

    let explicit_width = match resolve_float_width(node) {
        Ok(width) => width,
        Err(msg) => return BinaryVec3Outcome::Pending(format!("{tag}: {msg}")),
    };

    let raw_text = node.text().unwrap_or("");
    let bytes = match decode_base64_bounded(raw_text, budget) {
        Ok(bytes) => bytes,
        Err(Base64Error::TooLarge | Base64Error::BudgetExhausted) => {
            return BinaryVec3Outcome::Capped;
        }
        Err(Base64Error::InvalidCharacter) => {
            return BinaryVec3Outcome::Invalid(format!("{tag}: invalid base64 character"));
        }
        Err(Base64Error::InvalidPadding) => {
            return BinaryVec3Outcome::Invalid(format!("{tag}: invalid base64 padding"));
        }
        Err(Base64Error::InvalidLength) => {
            return BinaryVec3Outcome::Invalid(format!("{tag}: invalid base64 length"));
        }
    };

    let (width, count) = match (explicit_width, count_attr) {
        (Some(w), Some(c)) => {
            let Some(expected) = c.checked_mul(3).and_then(|n| n.checked_mul(w.byte_len())) else {
                return BinaryVec3Outcome::Capped;
            };
            if bytes.len() != expected {
                return BinaryVec3Outcome::Invalid(format!(
                    "{tag}: decoded byte length ({}) does not match count={c} ({expected} bytes)",
                    bytes.len()
                ));
            }
            (w, c)
        }
        (None, Some(c)) => {
            if c == 0 && bytes.is_empty() {
                return BinaryVec3Outcome::Decoded(Vec::new());
            }
            let Some(scalars) = c.checked_mul(3) else {
                return BinaryVec3Outcome::Capped;
            };
            let matched = [FloatWidth::F32, FloatWidth::F64]
                .into_iter()
                .find(|w| scalars.checked_mul(w.byte_len()) == Some(bytes.len()));
            let Some(w) = matched else {
                return BinaryVec3Outcome::Invalid(format!(
                    "{tag}: decoded byte length ({}) does not match count={c} for f32/f64 LE triples",
                    bytes.len()
                ));
            };
            (w, c)
        }
        (Some(w), None) => {
            if bytes.is_empty() {
                return BinaryVec3Outcome::Decoded(Vec::new());
            }
            let Some(stride) = w.byte_len().checked_mul(3) else {
                return BinaryVec3Outcome::Capped;
            };
            if bytes.len().checked_rem(stride) != Some(0) {
                return BinaryVec3Outcome::Invalid(format!(
                    "{tag}: decoded byte length ({}) is not divisible by triple stride ({stride})",
                    bytes.len()
                ));
            }
            let Some(c) = bytes.len().checked_div(stride) else {
                return BinaryVec3Outcome::Capped;
            };
            if c > MAX_BINARY_MESH_VERTICES {
                return BinaryVec3Outcome::Capped;
            }
            (w, c)
        }
        (None, None) => {
            return BinaryVec3Outcome::Pending(format!(
                "{tag}: missing count and elementType/sizeBit attributes"
            ));
        }
    };

    if !budget.charge_by(count) {
        return BinaryVec3Outcome::Capped;
    }

    let Some(stride) = width.byte_len().checked_mul(3) else {
        return BinaryVec3Outcome::Capped;
    };
    let mut out = Vec::new();
    for chunk in bytes.chunks_exact(stride) {
        let Some([x, y, z]) = decode_vec3(chunk, width) else {
            return BinaryVec3Outcome::Invalid(format!("{tag}: non-finite floating-point value"));
        };
        if normalize {
            let len = (x * x + y * y + z * z).sqrt();
            if !len.is_finite() || len <= NORMAL_ZERO_LEN_EPS {
                return BinaryVec3Outcome::Invalid(format!(
                    "{tag}: normal vector has zero or non-finite length"
                ));
            }
            out.push([x / len, y / len, z / len]);
        } else {
            out.push([x, y, z]);
        }
    }
    BinaryVec3Outcome::Decoded(out)
}

fn parse_count_attr(node: Node<'_, '_>) -> Result<Option<usize>, &'static str> {
    let Some(raw) = node.attribute("count") else {
        return Ok(None);
    };
    let parsed = raw
        .trim()
        .parse::<usize>()
        .map_err(|_| "invalid count attribute")?;
    Ok(Some(parsed))
}

fn resolve_float_width(node: Node<'_, '_>) -> Result<Option<FloatWidth>, String> {
    let by_bits = match node.attribute("sizeBit").map(str::trim) {
        None => None,
        Some("32") => Some(FloatWidth::F32),
        Some("64") => Some(FloatWidth::F64),
        Some(other) => return Err(format!("unsupported sizeBit `{other}` for float array")),
    };
    let by_type = match node
        .attribute("elementType")
        .map(|s| s.trim().to_ascii_lowercase())
        .as_deref()
    {
        None => None,
        Some("f32" | "float" | "float32" | "single") => Some(FloatWidth::F32),
        Some("f64" | "double" | "float64") => Some(FloatWidth::F64),
        Some(other) => return Err(format!("unsupported elementType `{other}` for float array")),
    };
    match (by_bits, by_type) {
        (Some(a), Some(b)) if a != b => {
            Err("conflicting sizeBit and elementType attributes".to_owned())
        }
        (Some(a), _) | (_, Some(a)) => Ok(Some(a)),
        (None, None) => Ok(None),
    }
}

fn resolve_index_width(node: Node<'_, '_>) -> Result<Option<IndexWidth>, String> {
    let by_bits = match node.attribute("sizeBit").map(str::trim) {
        None => None,
        Some("16") => Some(IndexWidth::U16),
        Some("32") => Some(IndexWidth::U32),
        Some("64") => Some(IndexWidth::U64),
        Some(other) => return Err(format!("unsupported sizeBit `{other}` for index array")),
    };
    let by_type = match node
        .attribute("elementType")
        .map(|s| s.trim().to_ascii_lowercase())
        .as_deref()
    {
        None => None,
        Some("u16" | "uint16" | "ushort" | "unsignedshort") => Some(IndexWidth::U16),
        Some("u32" | "uint32" | "uint" | "unsignedint") => Some(IndexWidth::U32),
        Some("u64" | "uint64" | "ulong" | "unsignedlong") => Some(IndexWidth::U64),
        Some(other) => return Err(format!("unsupported elementType `{other}` for index array")),
    };
    match (by_bits, by_type) {
        (Some(a), Some(b)) if a != b => {
            Err("conflicting sizeBit and elementType attributes".to_owned())
        }
        (Some(a), _) | (_, Some(a)) => Ok(Some(a)),
        (None, None) => Ok(None),
    }
}

fn decode_vec3(chunk: &[u8], width: FloatWidth) -> Option<[f64; 3]> {
    let (x, y, z) = match width {
        FloatWidth::F32 => {
            let x = f64::from(View::f32_le_at(chunk, 0)?);
            let y = f64::from(View::f32_le_at(chunk, 4)?);
            let z = f64::from(View::f32_le_at(chunk, 8)?);
            (x, y, z)
        }
        FloatWidth::F64 => {
            let [x, y, z] = View::finite_f64s_le_at::<3>(chunk, 0)?;
            (x, y, z)
        }
    };
    (x.is_finite() && y.is_finite() && z.is_finite()).then_some([x, y, z])
}

fn decode_triangle(chunk: &[u8], width: IndexWidth) -> Option<[u32; 3]> {
    match width {
        IndexWidth::U16 => {
            let a = u32::from(View::u16_le_at(chunk, 0)?);
            let b = u32::from(View::u16_le_at(chunk, 2)?);
            let c = u32::from(View::u16_le_at(chunk, 4)?);
            Some([a, b, c])
        }
        IndexWidth::U32 => {
            let a = View::u32_le_at(chunk, 0)?;
            let b = View::u32_le_at(chunk, 4)?;
            let c = View::u32_le_at(chunk, 8)?;
            Some([a, b, c])
        }
        IndexWidth::U64 => {
            let a = u32::try_from(View::u64_le_at(chunk, 0)?).ok()?;
            let b = u32::try_from(View::u64_le_at(chunk, 8)?).ok()?;
            let c = u32::try_from(View::u64_le_at(chunk, 16)?).ok()?;
            Some([a, b, c])
        }
    }
}

/// Bounded pure-Rust RFC 4648 base64 decoder skipping ASCII whitespace.
fn decode_base64_bounded(input: &str, budget: &WorkBudget) -> Result<Vec<u8>, Base64Error> {
    if input.len() > MAX_BINARY_BASE64_BYTES {
        return Err(Base64Error::TooLarge);
    }
    let mut out = Vec::new();
    let mut quantum = [0_u8; 4];
    let mut qlen: usize = 0;
    let mut saw_padding = false;
    let mut pad_count: usize = 0;

    for &byte in input.as_bytes() {
        if byte.is_ascii_whitespace() {
            continue;
        }
        if !budget.charge() {
            return Err(Base64Error::BudgetExhausted);
        }
        if byte == b'=' {
            if qlen < 2 {
                return Err(Base64Error::InvalidPadding);
            }
            saw_padding = true;
            pad_count = pad_count.checked_add(1).ok_or(Base64Error::TooLarge)?;
            if pad_count > 2 {
                return Err(Base64Error::InvalidPadding);
            }
            if let Some(slot) = quantum.get_mut(qlen) {
                *slot = 0;
            }
            qlen = qlen.checked_add(1).ok_or(Base64Error::TooLarge)?;
        } else {
            if saw_padding {
                return Err(Base64Error::InvalidPadding);
            }
            let val = decode_b64_digit(byte).ok_or(Base64Error::InvalidCharacter)?;
            let slot = quantum.get_mut(qlen).ok_or(Base64Error::TooLarge)?;
            *slot = val;
            qlen = qlen.checked_add(1).ok_or(Base64Error::TooLarge)?;
        }

        if qlen == 4 {
            let emit = 3_usize
                .checked_sub(pad_count)
                .ok_or(Base64Error::InvalidPadding)?;
            let new_len = out.len().checked_add(emit).ok_or(Base64Error::TooLarge)?;
            if new_len > MAX_BINARY_DECODED_BYTES {
                return Err(Base64Error::TooLarge);
            }
            let combined = (u32::from(quantum[0]) << 18)
                | (u32::from(quantum[1]) << 12)
                | (u32::from(quantum[2]) << 6)
                | u32::from(quantum[3]);
            let [_, b0, b1, b2] = combined.to_be_bytes();
            out.push(b0);
            if pad_count < 2 {
                out.push(b1);
            }
            if pad_count == 0 {
                out.push(b2);
            }
            qlen = 0;
            pad_count = 0;
        }
    }

    if qlen != 0 {
        return Err(Base64Error::InvalidLength);
    }

    Ok(out)
}

const fn decode_b64_digit(byte: u8) -> Option<u8> {
    match byte {
        b'A'..=b'Z' => byte.checked_sub(b'A'),
        b'a'..=b'z' => match byte.checked_sub(b'a') {
            Some(v) => v.checked_add(26),
            None => None,
        },
        b'0'..=b'9' => match byte.checked_sub(b'0') {
            Some(v) => v.checked_add(52),
            None => None,
        },
        b'+' => Some(62),
        b'/' => Some(63),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::{decode_base64_bounded, Base64Error};
    use cadmpeg_core::decode::WorkBudget;

    #[test]
    fn decodes_standard_base64_with_whitespace_and_rejects_bad_input() {
        let budget = WorkBudget::new(1024);
        assert_eq!(decode_base64_bounded("  \n\t ", &budget), Ok(Vec::new()));
        assert_eq!(decode_base64_bounded("TQ==", &budget), Ok(b"M".to_vec()));
        assert_eq!(decode_base64_bounded("TWE=", &budget), Ok(b"Ma".to_vec()));
        assert_eq!(
            decode_base64_bounded("TWFu\n", &budget),
            Ok(b"Man".to_vec())
        );
        assert_eq!(
            decode_base64_bounded("A", &budget),
            Err(Base64Error::InvalidLength)
        );
        assert_eq!(
            decode_base64_bounded("!!!=", &budget),
            Err(Base64Error::InvalidCharacter)
        );
        assert_eq!(
            decode_base64_bounded("TQ==AA==", &budget),
            Err(Base64Error::InvalidPadding)
        );
        let tiny = WorkBudget::new(2);
        assert_eq!(
            decode_base64_bounded("TWFu", &tiny),
            Err(Base64Error::BudgetExhausted)
        );
    }
}
