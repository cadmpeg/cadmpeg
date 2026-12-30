// SPDX-License-Identifier: Apache-2.0
//! Cross-block point scalar lane with derived physical positions.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use cadmpeg_ir::native::bytes::NativeBytes;

use crate::om::scalar::ShiftedBinary64;
use serde::{Deserialize, Serialize};

/// Exact cross-block scalar lane selected by a point-construction header.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(in crate::native) struct FeaturePointConstructionScalarLane {
    pub(in crate::native) id: String,
    pub(in crate::native) operation_label: String,
    pub(super) construction_header: String,
    pub(super) data_blocks: [String; 2],
    #[serde(flatten)]
    pub(super) values: PointScalarLaneValues,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct PointScalarLaneValues {
    pub(super) scalars: [ShiftedBinary64; 6],
    pub(super) positions: PointScalarPositions,
}

#[derive(Serialize, Deserialize)]
struct PointScalarLaneValuesWire {
    values: [f64; 6],
    raw_values: [NativeBytes<[u8; 8]>; 6],
    source_offsets: [u64; 6],
}

impl Serialize for PointScalarLaneValues {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        PointScalarLaneValuesWire {
            values: self.scalars.map(|scalar| scalar.value().get()),
            raw_values: self.scalars.map(ShiftedBinary64::raw).map(Into::into),
            source_offsets: self.positions.source_offsets(),
        }
        .serialize(serializer)
    }
}

impl<'de> Deserialize<'de> for PointScalarLaneValues {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let wire = PointScalarLaneValuesWire::deserialize(deserializer)?;
        let [first, second, third, fourth, fifth, sixth] = std::array::from_fn::<_, 6, _>(|i| {
            ShiftedBinary64::from_wire(wire.values[i], *wire.raw_values[i])
                .map_err(|error| format!("values/raw_values[{i}]: {error}"))
        });
        let scalars = [
            first.map_err(serde::de::Error::custom)?,
            second.map_err(serde::de::Error::custom)?,
            third.map_err(serde::de::Error::custom)?,
            fourth.map_err(serde::de::Error::custom)?,
            fifth.map_err(serde::de::Error::custom)?,
            sixth.map_err(serde::de::Error::custom)?,
        ];
        let target_source_offset = wire.source_offsets[1].checked_sub(5).ok_or_else(|| {
            serde::de::Error::custom("source_offsets[1]: target prefix underflow")
        })?;
        let positions = PointScalarPositions::new(wire.source_offsets[0], target_source_offset)
            .map_err(serde::de::Error::custom)?;
        if positions.source_offsets() != wire.source_offsets {
            return Err(serde::de::Error::custom(
                "source_offsets: inconsistent point scalar lane positions",
            ));
        }
        Ok(Self { scalars, positions })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct PointScalarPositions {
    offsets: [u64; 6],
}

impl PointScalarPositions {
    pub(super) fn new(first_source_offset: u64, target_source_offset: u64) -> Result<Self, String> {
        first_source_offset
            .checked_add(3)
            .ok_or("source_offsets[0]: span overflow")?;
        target_source_offset
            .checked_add(64)
            .ok_or("source_offsets: target span overflow")?;
        let mut offsets = [first_source_offset; 6];
        for (slot, offset) in offsets.iter_mut().enumerate().skip(1) {
            let step = cadmpeg_core::decode::u64_from_index(slot)
                .checked_sub(1)
                .and_then(|delta| delta.checked_mul(8))
                .and_then(|bytes| bytes.checked_add(5))
                .ok_or("source_offsets: target span overflow")?;
            *offset = target_source_offset
                .checked_add(step)
                .ok_or("source_offsets: target span overflow")?;
        }
        Ok(Self { offsets })
    }

    fn source_offsets(self) -> [u64; 6] {
        self.offsets
    }
}

#[cfg(test)]
mod tests {
    use super::FeaturePointConstructionScalarLane;
    use crate::test_support::test_wire::with_member;
    use cadmpeg_core::serde_erase::json;

    #[test]
    fn point_scalar_lane_requires_derived_positions_and_complete_physical_spans() {
        let wire: serde_json::Value = serde_json::from_str(
            r#"{"id":"lane","operation_label":"operation","construction_header":"header",
                "data_blocks":["first","second"],"values":[1.0,2.0,3.0,4.0,5.0,6.0],
                "raw_values":["2ff0000000000000","3000000000000000","3008000000000000",
                              "3010000000000000","3014000000000000","3018000000000000"],
                "source_offsets":[100,110,118,126,134,142]}"#,
        )
        .unwrap();
        for slot in 2..6 {
            let mut invalid = wire.clone();
            invalid["source_offsets"][slot] =
                cadmpeg_core::json!(wire["source_offsets"][slot].as_u64().unwrap() + 1);
            let error =
                json::from_value::<FeaturePointConstructionScalarLane>(invalid).unwrap_err();
            assert!(error.to_string().contains("source_offsets"));
        }
        for offsets in [
            [u64::MAX - 2, 110, 118, 126, 134, 142],
            [100, 4, 12, 20, 28, 36],
            [
                100,
                u64::MAX - 58,
                u64::MAX - 50,
                u64::MAX - 42,
                u64::MAX - 34,
                u64::MAX - 26,
            ],
        ] {
            let error = json::from_value::<FeaturePointConstructionScalarLane>(with_member(
                &wire,
                "source_offsets",
                cadmpeg_core::json!(offsets),
            ))
            .unwrap_err();
            assert!(error.to_string().contains("source_offsets"));
        }
        let mut boundary = wire;
        boundary["source_offsets"] = cadmpeg_core::json!([
            u64::MAX - 3,
            u64::MAX - 59,
            u64::MAX - 51,
            u64::MAX - 43,
            u64::MAX - 35,
            u64::MAX - 27
        ]);
        let lane: FeaturePointConstructionScalarLane = json::from_value(boundary.clone()).unwrap();
        assert_eq!(json::to_value(lane).unwrap(), boundary);
    }
}
