// SPDX-License-Identifier: Apache-2.0
//! Low-level native record byte writers for source-less generation.

use cadmpeg_asm::units::LEN_TO_MM;
use cadmpeg_core::decode::u64_from_index;

use cadmpeg_core::CodecError;
use cadmpeg_ir::topology::Body;
use cadmpeg_ir::transform::Transform;

use crate::writer::generate::index::NativeGenerationIndex;
use crate::writer::primitives::native_bool;
use cadmpeg_f3d_native::native::F3dNative;

pub(super) fn native_ident(bytes: &mut Vec<u8>, value: &str) -> Result<(), CodecError> {
    native_text(bytes, 0x0d, value)
}

pub(super) fn native_subident(bytes: &mut Vec<u8>, value: &str) -> Result<(), CodecError> {
    native_text(bytes, 0x0e, value)
}

fn native_geometry_base(bytes: &mut Vec<u8>, kind: &str, base: &str) -> Result<(), CodecError> {
    native_subident(bytes, kind)?;
    native_ident(bytes, base)?;
    native_ref(bytes, -1);
    native_i64(bytes, -1);
    native_ref(bytes, -1);
    Ok(())
}

pub(super) fn native_curve_base(bytes: &mut Vec<u8>, kind: &str) -> Result<(), CodecError> {
    native_geometry_base(bytes, kind, "curve")
}

pub(super) fn native_intcurve_base(bytes: &mut Vec<u8>, reversed: bool) -> Result<(), CodecError> {
    native_curve_base(bytes, "intcurve")?;
    bytes.push(native_bool(reversed));
    Ok(())
}

pub(super) fn native_surface_base(bytes: &mut Vec<u8>, kind: &str) -> Result<(), CodecError> {
    native_geometry_base(bytes, kind, "surface")?;
    if kind == "spline" {
        bytes.push(native_bool(false));
    }
    Ok(())
}

pub(super) fn native_string(bytes: &mut Vec<u8>, value: &str) -> Result<(), CodecError> {
    native_text(bytes, 0x07, value)
}

pub(super) fn native_u16_string(bytes: &mut Vec<u8>, value: &str) -> Result<(), CodecError> {
    native_text(bytes, 0x08, value)
}

/// Emit a native string using the minimal length-prefix width: `0x07` (u8) for
/// values up to 255 bytes, `0x08` (u16) up to 65535, otherwise `0x09` with a
/// ref-width (8-byte in generated `BinaryFile8` streams) length prefix.
/// The serializer stores law-formula names this way, so the width follows the
/// text length rather than a fixed tag.
pub(super) fn native_length_prefixed_string(
    bytes: &mut Vec<u8>,
    value: &str,
) -> Result<(), CodecError> {
    let tag = match value.len() {
        0..=0xff => 0x07,
        0x100..=0xffff => 0x08,
        _ => 0x09,
    };
    native_text(bytes, tag, value)
}

/// Write `value` under `tag`, which states the width of the length: two bytes
/// for `0x08`, eight for `0x09`, else one.
fn native_text(bytes: &mut Vec<u8>, tag: u8, value: &str) -> Result<(), CodecError> {
    let width = match tag {
        0x08 => 2,
        0x09 => 8,
        _ => 1,
    };
    let length = u64_from_index(value.len()).to_le_bytes();
    if length[width..].iter().any(|byte| *byte != 0) {
        return Err(CodecError::NotImplemented(format!(
            "F3D native text of {} bytes exceeds a {width}-byte length",
            value.len()
        )));
    }
    bytes.push(tag);
    bytes.extend_from_slice(&length[..width]);
    bytes.extend_from_slice(value.as_bytes());
    Ok(())
}

pub(super) fn native_ref(bytes: &mut Vec<u8>, value: i64) {
    bytes.push(0x0c);
    bytes.extend_from_slice(&value.to_le_bytes());
}

pub(super) fn native_record_index(base: i64, ordinal: usize) -> Result<i64, CodecError> {
    let ordinal = i64::try_from(ordinal)
        .map_err(|_| CodecError::NotImplemented("F3D record ordinal exceeds i64".into()))?;
    base.checked_add(ordinal)
        .ok_or_else(|| CodecError::NotImplemented("F3D record index exceeds i64".into()))
}

pub(super) fn native_i64(bytes: &mut Vec<u8>, value: i64) {
    bytes.push(0x04);
    bytes.extend_from_slice(&value.to_le_bytes());
}

pub(super) fn native_enum(bytes: &mut Vec<u8>, value: i64) {
    bytes.push(0x15);
    bytes.extend_from_slice(&value.to_le_bytes());
}

/// The stored bytes of `value`, negative zero as zero: a number has one zero
/// (cadir-v11.md §2.5), so a document writes the same file from memory and
/// from its CADIR JSON.
pub(super) fn f64_bytes(value: f64) -> [u8; 8] {
    (value + 0.0).to_le_bytes()
}

pub(super) fn native_f64(bytes: &mut Vec<u8>, value: f64) {
    bytes.push(0x06);
    bytes.extend_from_slice(&f64_bytes(value));
}

pub(super) fn native_point(bytes: &mut Vec<u8>, point: [f64; 3]) {
    bytes.push(0x13);
    for value in point {
        bytes.extend_from_slice(&f64_bytes(value));
    }
}

/// A point or a length-bearing triple in millimetres, stored in the length
/// unit of the record.
pub(super) fn native_length_point(bytes: &mut Vec<u8>, millimetres: [f64; 3]) {
    native_point(bytes, millimetres.map(|value| value / LEN_TO_MM));
}

pub(super) fn native_optional_f64(bytes: &mut Vec<u8>, value: Option<f64>) {
    match value {
        Some(value) => {
            bytes.push(0x0a);
            native_f64(bytes, value);
        }
        None => bytes.push(0x0b),
    }
}

pub(super) fn native_vector(bytes: &mut Vec<u8>, vector: [f64; 3]) {
    bytes.push(0x14);
    for value in vector {
        bytes.extend_from_slice(&f64_bytes(value));
    }
}

pub(super) fn native_transform(
    bytes: &mut Vec<u8>,
    topology: &NativeGenerationIndex<'_>,
    body: &Body,
    transform: Transform,
) -> Result<(), CodecError> {
    native_ident(bytes, "transform")?;
    for vector in [
        [
            transform.rows()[0][0],
            transform.rows()[1][0],
            transform.rows()[2][0],
        ],
        [
            transform.rows()[0][1],
            transform.rows()[1][1],
            transform.rows()[2][1],
        ],
        [
            transform.rows()[0][2],
            transform.rows()[1][2],
            transform.rows()[2][2],
        ],
        [
            transform.rows()[0][3] / LEN_TO_MM,
            transform.rows()[1][3] / LEN_TO_MM,
            transform.rows()[2][3] / LEN_TO_MM,
        ],
    ] {
        native_vector(bytes, vector);
    }
    native_f64(bytes, transform.rows()[3][3]);
    let hints = topology.transform_hints.get(body.id.as_str()).map_or_else(
        || derived_transform_hints(transform),
        |hints| [hints.rotation, hints.reflection, hints.shear],
    );
    for hint in hints {
        bytes.push(native_bool(hint));
    }
    Ok(())
}

/// The rotation, reflection and shear flags of `transform`. A diagonal linear
/// part scales and mirrors; two negative scales are a half turn.
fn derived_transform_hints(transform: Transform) -> [bool; 3] {
    let rows = transform.rows();
    let columns = [0, 1, 2].map(|column| [0, 1, 2].map(|row| rows[row][column]));
    let dot = |a: [f64; 3], b: [f64; 3]| a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
    let scale = columns
        .iter()
        .map(|column| dot(*column, *column))
        .fold(1.0f64, f64::max);
    let shear = [(0, 1), (0, 2), (1, 2)]
        .iter()
        .any(|&(a, b)| dot(columns[a], columns[b]).abs() > f64::EPSILON * scale);
    let reflection = transform.orientation().is_some_and(|sign| sign < 0.0);
    let diagonal = (0..3).all(|row| (0..3).all(|column| row == column || rows[row][column] == 0.0));
    let mirrored = (0..3).filter(|&axis| rows[axis][axis] < 0.0).count();
    [!diagonal || mirrored == 2, reflection, shear]
}

pub(super) fn native_history_tail(
    bytes: &mut Vec<u8>,
    native: &F3dNative,
) -> Result<(), CodecError> {
    let histories = native.asm_histories.as_slice();
    if histories.is_empty() {
        native_ident(bytes, "delta_state")?;
        return Ok(());
    }
    if histories.len() != 1 {
        return Err(CodecError::NotImplemented(
            "source-less F3D generation supports one ASM history stream".into(),
        ));
    }
    let history = &histories[0];
    if let Some(preamble) = history.preamble {
        for name in ["Begin", "of", "ASM", "History"] {
            native_subident(bytes, name)?;
        }
        native_ident(bytes, "Data")?;
        native_ident(bytes, "history_stream")?;
        native_i64(bytes, preamble.stream_size);
        native_i64(bytes, preamble.stream_size);
        native_i64(bytes, 0);
        native_i64(bytes, preamble.history_entry_count);
        for reference in [-1, 0, 1, -1] {
            native_ref(bytes, reference);
        }
        bytes.push(0x11);
    }
    for state in history.states() {
        native_ident(bytes, "delta_state")?;
        native_i64(bytes, state.state_id);
        native_i64(bytes, state.version_flag);
        native_i64(bytes, state.state_flag);
        native_ref(bytes, state.previous_ref.unwrap_or(-1));
        native_ref(bytes, state.next_ref.unwrap_or(-1));
        native_ref(bytes, state.node_index);
        native_ref(bytes, state.partner_ref.unwrap_or(-1));
        native_ref(bytes, state.owner_ref);
        bytes.push(0x0b);
        for board in &state.bulletin_boards {
            native_i64(bytes, 1);
            native_ref(bytes, board.owner_ref);
            native_i64(bytes, board.number);
            for change in &board.changes {
                native_i64(bytes, 1);
                native_ref(bytes, change.old_ref().unwrap_or(-1));
                native_ref(bytes, change.new_ref().unwrap_or(-1));
            }
            native_i64(bytes, 0);
        }
        native_i64(bytes, 0);
        bytes.push(0x11);
        for record in &state.records {
            bytes.extend_from_slice(&record.raw_bytes);
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::derived_transform_hints;
    use cadmpeg_ir::transform::Transform;

    #[test]
    fn a_scale_or_a_mirror_is_no_rotation() {
        let diagonal = |[x, y, z]: [f64; 3]| {
            Transform::affine([[x, 0.0, 0.0, 5.0], [0.0, y, 0.0, 0.0], [0.0, 0.0, z, 0.0]]).unwrap()
        };
        for (linear, hints) in [
            ([1.0, 1.0, 1.0], [false, false, false]),
            ([2.0, 2.0, 2.0], [false, false, false]),
            ([-1.0, 1.0, 1.0], [false, true, false]),
            ([-2.0, -2.0, -2.0], [false, true, false]),
            ([-1.0, -1.0, 1.0], [true, false, false]),
        ] {
            assert_eq!(
                derived_transform_hints(diagonal(linear)),
                hints,
                "{linear:?}"
            );
        }
        let turned = Transform::affine([
            [0.0, -2.0, 0.0, 0.0],
            [2.0, 0.0, 0.0, 0.0],
            [0.0, 0.0, 2.0, 0.0],
        ])
        .unwrap();
        assert_eq!(derived_transform_hints(turned), [true, false, false]);
    }
}
