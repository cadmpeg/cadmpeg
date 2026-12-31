// SPDX-License-Identifier: Apache-2.0
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use crate::reader::Cursor;
use crate::units::MM_PER_CM;
use cadmpeg_core::CodecError;
use cadmpeg_ir::scalar::{FiniteReal, PositiveReal};
use cadmpeg_ir::transform::Transform;
use serde::{Deserialize, Serialize};

pub(crate) const TRANSFORM_PREFIX: u32 = 0x0000_0203;

/// A finite matrix whose implicit cells agree with its compact encoding masks.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(try_from = "CompactMatrixWire", into = "CompactMatrixWire")]
pub(crate) struct CompactMatrix {
    value_mask: u16,
    zero_mask: u16,
    matrix: [[FiniteReal; 4]; 4],
}

#[derive(Serialize, Deserialize)]
struct CompactMatrixWire {
    value_mask: u16,
    zero_mask: u16,
    matrix: [[f64; 4]; 4],
}

pub(crate) fn decode_masked_matrix<const N: usize>(
    value_mask: u16,
    zero_mask: u16,
    mut explicit: impl FnMut(usize) -> Result<FiniteReal, CodecError>,
) -> Result<[[FiniteReal; N]; N], CodecError> {
    let cells = N
        .checked_mul(N)
        .and_then(|count| u32::try_from(count).ok())
        .ok_or_else(|| CodecError::malformed("compact matrix size overflows"))?;
    if cells < 16 && (value_mask | zero_mask).checked_shr(cells).unwrap_or(0) != 0 {
        return Err(CodecError::malformed(format_args!(
            "compact matrix mask names a cell outside its {N}-by-{N} matrix"
        )));
    }
    let (mut ones, mut zeros) = (value_mask, zero_mask);
    let mut matrix = [[FiniteReal::ZERO; N]; N];
    for (index, value) in matrix.iter_mut().flatten().enumerate() {
        *value = match (ones & 1 != 0, zeros & 1 != 0) {
            (false, false) => explicit(index)?,
            (true, false) => FiniteReal::ONE,
            (false, true) => FiniteReal::ZERO,
            (true, true) => FiniteReal::ONE.negated(),
        };
        ones >>= 1;
        zeros >>= 1;
    }
    Ok(matrix)
}

impl CompactMatrix {
    pub(crate) fn masks(&self) -> (u16, u16) {
        (self.value_mask, self.zero_mask)
    }

    pub(crate) fn try_new(
        value_mask: u16,
        zero_mask: u16,
        explicit: impl FnMut(usize) -> Result<FiniteReal, CodecError>,
    ) -> Result<Self, CodecError> {
        let matrix = decode_masked_matrix(value_mask, zero_mask, explicit)?;
        Ok(Self {
            value_mask,
            zero_mask,
            matrix,
        })
    }

    pub(crate) fn try_from_rows(
        value_mask: u16,
        zero_mask: u16,
        matrix: [[f64; 4]; 4],
    ) -> Result<Self, CodecError> {
        let expected = Self::try_new(value_mask, zero_mask, |index| {
            FiniteReal::new(matrix[index / 4][index % 4]).ok_or_else(|| {
                CodecError::malformed(format_args!("compact matrix[{index}] is not finite"))
            })
        })?;
        if expected.rows() != matrix {
            return Err(CodecError::Malformed(
                "compact matrix disagrees with value_mask or zero_mask".into(),
            ));
        }
        Ok(expected)
    }

    pub(crate) fn rows(&self) -> [[f64; 4]; 4] {
        self.matrix.map(|row| row.map(FiniteReal::get))
    }

    pub(crate) fn placement(&self) -> Option<Transform> {
        Transform::from_matrix(self.rows())?.scaled_translation(PositiveReal::new(MM_PER_CM)?)
    }
}

impl Cursor<'_> {
    pub(crate) fn compact_matrix(&mut self) -> Result<CompactMatrix, CodecError> {
        let value_mask = self.u16("compact matrix value mask")?;
        let zero_mask = self.u16("compact matrix zero mask")?;
        CompactMatrix::try_new(value_mask, zero_mask, |_| self.f64("compact matrix cell"))
    }

    pub(crate) fn prefixed_matrix(&mut self) -> Result<(bool, CompactMatrix), CodecError> {
        let prefixed = self.peek_u32("compact matrix prefix")? == TRANSFORM_PREFIX;
        if prefixed {
            self.skip(4, "compact matrix prefix")?;
        }
        Ok((prefixed, self.compact_matrix()?))
    }
}

impl TryFrom<CompactMatrixWire> for CompactMatrix {
    type Error = CodecError;

    fn try_from(wire: CompactMatrixWire) -> Result<Self, Self::Error> {
        Self::try_from_rows(wire.value_mask, wire.zero_mask, wire.matrix)
    }
}

impl From<CompactMatrix> for CompactMatrixWire {
    fn from(value: CompactMatrix) -> Self {
        Self {
            value_mask: value.value_mask,
            zero_mask: value.zero_mask,
            matrix: value.rows(),
        }
    }
}

pub(crate) mod assembly_wire {
    use super::CompactMatrix;
    use serde::{Deserialize, Deserializer, Serialize, Serializer};

    #[derive(Serialize, Deserialize)]
    struct Wire {
        transform_encoding: [u16; 2],
        transform: [[f64; 4]; 4],
    }

    pub(crate) fn serialize<S: Serializer>(
        matrix: &CompactMatrix,
        serializer: S,
    ) -> Result<S::Ok, S::Error> {
        Wire {
            transform_encoding: [matrix.value_mask, matrix.zero_mask],
            transform: matrix.rows(),
        }
        .serialize(serializer)
    }

    pub(crate) fn deserialize<'de, D: Deserializer<'de>>(
        deserializer: D,
    ) -> Result<CompactMatrix, D::Error> {
        cadmpeg_core::absent_key::deserialize_admitted(deserializer, |wire: Wire| {
            CompactMatrix::try_from_rows(
                wire.transform_encoding[0],
                wire.transform_encoding[1],
                wire.transform,
            )
        })
    }
}

#[cfg(test)]
mod tests {
    use super::CompactMatrix;
    use cadmpeg_core::serde_erase::json;

    #[test]
    fn masks_select_explicit_positive_zero_and_negative_cells() {
        let mut indices = Vec::new();
        let matrix = CompactMatrix::try_new(0x000a, 0xfffc, |index| {
            indices.push(index);
            Ok(cadmpeg_ir::scalar::FiniteReal::new(2.5).expect("finite matrix cell"))
        })
        .expect("matrix fixture agrees with its masks");
        assert_eq!(indices, [0]);
        assert_eq!(matrix.rows()[0], [2.5, 1.0, 0.0, -1.0]);
        let wire = json::to_value(matrix).expect("matrix fixture agrees with its masks");
        assert_eq!(
            json::from_value::<CompactMatrix>(wire.clone())
                .expect("matrix fixture agrees with its masks"),
            matrix
        );
        for column in 1..4 {
            let mut invalid = wire.clone();
            invalid["matrix"][0][column] = cadmpeg_core::json!(3.0);
            assert!(json::from_value::<CompactMatrix>(invalid).is_err());
        }
        for value in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
            assert!(CompactMatrix::try_from_rows(0, 0, [[value; 4]; 4]).is_err());
            let mut rows = matrix.rows();
            rows[0][1] = value;
            assert!(CompactMatrix::try_from_rows(0x000a, 0xfffc, rows).is_err());
        }
    }
}
