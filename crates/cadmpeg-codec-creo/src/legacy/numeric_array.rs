// SPDX-License-Identifier: Apache-2.0

use super::{NumericRun, RowFault};
use cadmpeg_core::decode::index_from_u32;
use serde::Serialize;

/// Numeric source runs whose total count equals the declared extent product.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct NumericArray<T> {
    dimensions: Vec<u32>,
    runs: Vec<NumericRun<T>>,
    #[serde(skip)]
    element_count: usize,
}

impl<T> NumericArray<T> {
    pub(super) fn try_new(
        dimensions: Vec<u32>,
        runs: Vec<NumericRun<T>>,
    ) -> Result<Self, RowFault> {
        let expected = dimensions
            .iter()
            .try_fold(1usize, |count, dimension| {
                count.checked_mul(index_from_u32(*dimension))
            })
            .ok_or(RowFault::Unread)?;
        let actual = runs
            .iter()
            .try_fold(0usize, |count, run| {
                count.checked_add(index_from_u32(run.count))
            })
            .ok_or(RowFault::Unread)?;
        if expected != actual {
            return Err(RowFault::Miscounted);
        }
        Ok(Self {
            dimensions,
            runs,
            element_count: actual,
        })
    }

    pub(crate) fn dimensions(&self) -> &[u32] {
        &self.dimensions
    }
    pub(crate) fn runs(&self) -> &[NumericRun<T>] {
        &self.runs
    }
    pub(super) fn element_count(&self) -> usize {
        self.element_count
    }
}

#[cfg(test)]
mod tests {
    use crate::legacy::{NumericPayload, NumericRun};
    use cadmpeg_core::serde_erase::json;

    #[test]
    fn rejects_incomplete_or_overflowing_extent_products() {
        assert!(
            NumericPayload::array(vec![2, 2], vec![NumericRun { count: 3, value: 0 }]).is_none()
        );
        assert!(
            NumericPayload::array(vec![2, 2], vec![NumericRun { count: 5, value: 0 }]).is_none()
        );
        assert!(
            NumericPayload::array(vec![u32::MAX; 3], vec![NumericRun { count: 0, value: 0 }])
                .is_none()
        );
    }

    #[test]
    fn preserves_array_wire_shape_and_zero_extents() {
        let payload = NumericPayload::array(
            vec![2, 2],
            vec![NumericRun {
                count: 4,
                value: -1,
            }],
        )
        .expect("complete array");
        assert_eq!(
            json::to_value(payload).expect("array JSON"),
            cadmpeg_core::json!({"form": "array", "dimensions": [2, 2], "runs": [{"count": 4, "value": -1}]})
        );
        assert!(NumericPayload::<i32>::array(vec![0], vec![]).is_some());
    }
}
