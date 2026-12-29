// SPDX-License-Identifier: Apache-2.0
//! Signed Q1.55 scalars used by datum-CSYS pairs.

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Q155 {
    raw: [u8; 7],
    value_bits: u64,
}

impl Q155 {
    pub(super) fn from_raw(raw: [u8; 7]) -> Option<Self> {
        let unsigned = raw
            .into_iter()
            .fold(0_u64, |value, byte| (value << 8) | u64::from(byte));
        let signed = i64::try_from(unsigned).ok()?;
        let signed = if unsigned & (1_u64 << 55) == 0 {
            signed
        } else {
            signed - (1_i64 << 56)
        };
        let high = i32::try_from(signed.div_euclid(1_i64 << 24)).ok()?;
        let low = u32::try_from(signed.rem_euclid(1_i64 << 24)).ok()?;
        let value = f64::from(high) / 2_147_483_648.0 + f64::from(low) / 36_028_797_018_963_968.0;
        Some(Self {
            raw,
            value_bits: value.to_bits(),
        })
    }

    pub(crate) fn raw(self) -> [u8; 7] {
        self.raw
    }

    pub(crate) fn value(self) -> f64 {
        f64::from_bits(self.value_bits)
    }

    pub(crate) fn from_wire(value: f64, raw: [u8; 7]) -> Result<Self, &'static str> {
        super::decode_fixed_wire(
            &value,
            raw,
            Self::from_raw,
            |s| s.value(),
            "signed Q1.55 raw_values must form a valid signed atom",
            "values must match signed Q1.55 raw_values",
        )
    }
}

pub(crate) trait Fixed7Scalar: Copy {
    #[cfg(test)]
    fn raw(self) -> [u8; 7];
    #[cfg(test)]
    fn value(self) -> f64;
    fn from_wire(value: f64, raw: [u8; 7]) -> Result<Self, &'static str>;
}

impl Fixed7Scalar for Q155 {
    #[cfg(test)]
    fn raw(self) -> [u8; 7] {
        self.raw()
    }
    #[cfg(test)]
    fn value(self) -> f64 {
        self.value()
    }
    fn from_wire(value: f64, raw: [u8; 7]) -> Result<Self, &'static str> {
        Self::from_wire(value, raw)
    }
}

pub(crate) mod pair_wire {
    use super::Fixed7Scalar;
    use serde::{Deserialize, Deserializer};
    #[cfg(test)]
    use serde::{Serialize, Serializer};

    #[derive(Deserialize)]
    #[cfg_attr(test, derive(Serialize))]
    struct Wire {
        values: [f64; 2],
        raw_values: [cadmpeg_ir::native::bytes::NativeBytes<[u8; 7]>; 2],
    }

    #[cfg(test)]
    pub(crate) fn serialize<T: Fixed7Scalar, S: Serializer>(
        values: &[T; 2],
        serializer: S,
    ) -> Result<S::Ok, S::Error> {
        Wire {
            values: values.map(T::value),
            raw_values: values.map(T::raw).map(Into::into),
        }
        .serialize(serializer)
    }

    pub(crate) fn deserialize<'de, T: Fixed7Scalar, D: Deserializer<'de>>(
        deserializer: D,
    ) -> Result<[T; 2], D::Error> {
        let wire = Wire::deserialize(deserializer)?;
        let [a, b] = std::array::from_fn(|i| T::from_wire(wire.values[i], *wire.raw_values[i]));
        Ok([
            a.map_err(serde::de::Error::custom)?,
            b.map_err(serde::de::Error::custom)?,
        ])
    }
}

#[cfg(test)]
mod numeric_tests {
    use super::Q155;
    use cadmpeg_core::serde_erase::json;

    #[test]
    fn q155_pair_wire_roundtrips_rounded_values_and_exact_source_bytes() {
        #[derive(Debug, serde::Serialize, serde::Deserialize)]
        struct Pair {
            #[serde(with = "super::pair_wire")]
            scalars: [Q155; 2],
        }

        let raw = [
            [0x74, 0x46, 0xa1, 0xf1, 0x9b, 0x53, 0x38],
            [0x50, 0xff, 0x89, 0xab, 0xac, 0x0d, 0xee],
        ];
        let scalars = raw.map(|bytes| Q155::from_raw(bytes).expect("valid signed atom"));
        let encoded = json::to_value(Pair { scalars }).expect("serialize pair");
        assert_eq!(encoded["scalars"]["raw_values"][0], "7446a1f19b5338");
        assert_eq!(encoded["scalars"]["raw_values"][1], "50ff89abac0dee");
        let decoded: Pair = json::from_value(encoded.clone()).expect("deserialize pair");
        assert_eq!(decoded.scalars, scalars);

        let mut wrong_value = encoded.clone();
        wrong_value["scalars"]["values"][1] = cadmpeg_core::json!(0.5);
        assert!(json::from_value::<Pair>(wrong_value).is_err());
        let mut wrong_raw = encoded;
        wrong_raw["scalars"]["raw_values"][1] = cadmpeg_core::json!("00000000000000");
        assert!(json::from_value::<Pair>(wrong_raw).is_err());
    }
}
