// SPDX-License-Identifier: Apache-2.0
//! Finite support-UV tuples with their exact packing marker.

use super::{SupportUv, SupportUvLane};
use cadmpeg_ir::scalar::FiniteReal;
use cadmpeg_ir::scalar::FiniteVector;

/// The exact packing marker of a support-UV values array.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SupportUvPacking {
    /// Marker 2: two scalars per tuple.
    Form2,
    /// Marker 3: two scalars per tuple.
    Form3,
    /// Marker 4: four scalars per tuple.
    Form4,
}

impl TryFrom<u8> for SupportUvPacking {
    type Error = &'static str;
    fn try_from(marker: u8) -> Result<Self, Self::Error> {
        match marker {
            2 => Ok(Self::Form2),
            3 => Ok(Self::Form3),
            4 => Ok(Self::Form4),
            _ => Err("marker: must be 2, 3, or 4"),
        }
    }
}
impl SupportUvPacking {
    fn marker(self) -> u8 {
        match self {
            Self::Form2 => 2,
            Self::Form3 => 3,
            Self::Form4 => 4,
        }
    }
    fn width(self) -> usize {
        match self {
            Self::Form2 | Self::Form3 => 2,
            Self::Form4 => 4,
        }
    }
}

/// Exact finite packed support tuples with their packing marker.
#[derive(Debug, Clone, PartialEq)]
pub struct SupportUvValues {
    packing: SupportUvPacking,
    values: Vec<FiniteReal>,
    count: u32,
}
impl SupportUvValues {
    /// Admit the exact finite scalars of one complete tuple set.
    pub fn new(packing: SupportUvPacking, values: Vec<f64>) -> Result<Self, &'static str> {
        let count = u32::try_from(values.len()).map_err(|_| "values: scalar count exceeds u32")?;
        if values.is_empty() || !values.len().is_multiple_of(packing.width()) {
            return Err("values: must contain nonempty complete tuples for marker");
        }
        let mut finite = Vec::new();
        for value in values {
            finite.push(FiniteReal::new(value).ok_or("values: scalars must be finite")?);
        }
        Ok(Self {
            packing,
            values: finite,
            count,
        })
    }

    /// The number of stored scalars.
    pub fn count(&self) -> u32 {
        self.count
    }
    /// The exact packing marker byte.
    pub fn marker(&self) -> u8 {
        self.packing.marker()
    }
    pub(super) fn packing(&self) -> SupportUvPacking {
        self.packing
    }
    pub(super) fn row_count(&self) -> usize {
        self.values.len() / self.packing.width()
    }
    /// The stored scalars in source order.
    pub fn values(&self) -> &[FiniteReal] {
        &self.values
    }
    /// The stored scalars as plain values.
    #[cfg(any(test, feature = "test-support"))]
    pub fn into_values(self) -> Vec<f64> {
        self.values.into_iter().map(FiniteReal::get).collect()
    }

    pub(super) fn support_uv(&self, sample_count: usize) -> SupportUv {
        if sample_count < 2 {
            return [None, None];
        }
        let rows = self.row_count();
        if rows != sample_count && sample_count.checked_add(1) != Some(rows) {
            return [None, None];
        }
        let first = self
            .values()
            .chunks_exact(self.packing.width())
            .take(sample_count)
            .map(|row| FiniteVector::from([row[0], row[1]]))
            .collect();
        let second = match self.packing {
            SupportUvPacking::Form2 | SupportUvPacking::Form3 => None,
            SupportUvPacking::Form4 => Some(
                self.values()
                    .chunks_exact(4)
                    .take(sample_count)
                    .map(|row| FiniteVector::from([row[2], row[3]]))
                    .collect(),
            ),
        };
        [
            SupportUvLane::from_checked(first, sample_count),
            second.and_then(|values| SupportUvLane::from_checked(values, sample_count)),
        ]
    }
}

#[cfg(test)]
mod tests {
    use super::{SupportUvPacking, SupportUvValues};

    #[test]
    fn packing_requires_complete_finite_tuples() {
        for marker in [2, 3, 4] {
            let packing = SupportUvPacking::try_from(marker).unwrap();
            let width = packing.width();
            let values =
                SupportUvValues::new(packing, (0..width * 2).map(|_| 0.0).collect::<Vec<_>>())
                    .unwrap();
            assert_eq!(values.marker(), marker);
            assert_eq!(values.support_uv(2)[1].is_some(), marker == 4);
            for len in [0, width * 2 + 1] {
                assert!(
                    SupportUvValues::new(packing, (0..len).map(|_| 0.0).collect::<Vec<_>>())
                        .is_err()
                );
            }
            let mut values = (0..width * 2).map(|_| 0.0).collect::<Vec<_>>();
            values[0] = f64::NAN;
            assert!(SupportUvValues::new(packing, values).is_err());
        }
        assert!(SupportUvPacking::try_from(1).is_err());
    }

    #[test]
    fn seam_wrapped_values_array_keeps_chart_rows() {
        let values = SupportUvValues::new(
            SupportUvPacking::Form2,
            vec![0.0, 1.0, 2.0, 3.0, std::f64::consts::TAU, 1.0],
        )
        .unwrap();
        let lanes = values.support_uv(2);
        let lane = lanes[0]
            .as_ref()
            .expect("n + 1 rows should keep the n chart rows");
        assert_eq!(lane.as_slice().len(), 2);
        assert_eq!(lane.as_slice()[0].get(), [0.0, 1.0]);
        assert_eq!(lane.as_slice()[1].get(), [2.0, 3.0]);
        assert!(values.support_uv(1)[0].is_none());
        assert!(values.support_uv(4)[0].is_none());
    }
}
