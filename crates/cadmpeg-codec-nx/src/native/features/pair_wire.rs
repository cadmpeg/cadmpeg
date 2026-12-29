// SPDX-License-Identifier: Apache-2.0
//! Wire adapters for closed scalar-pair framing.
use cadmpeg_ir::native::bytes::NativeBytes;

use super::{
    FeatureDatumCsysPayloadFixedPair, FeatureSketchPayloadFixedPair, FeatureSketchPayloadMixedPair,
    Serialize, SketchScaledAtom, Q155,
};

#[derive(Serialize)]
struct FixedPairRef<'a, T: Serialize> {
    id: &'a str,
    operation_label: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    datum_csys_payload: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    construction_payload: Option<&'a str>,
    ordinal: u32,
    #[serde(flatten)]
    values: T,
    discriminator: NativeBytes<&'a [u8]>,
    payload_offset: u64,
    value_payload_offsets: [u64; 2],
    source_offset: u64,
    value_source_offsets: [u64; 2],
}

#[derive(Serialize)]
struct FixedValues {
    values: [f64; 2],
    raw_values: [NativeBytes<[u8; 7]>; 2],
}

impl Serialize for FeatureDatumCsysPayloadFixedPair {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        FixedPairRef {
            id: &self.id,
            operation_label: &self.operation_label,
            datum_csys_payload: Some(&self.datum_csys_payload),
            construction_payload: None,
            ordinal: self.ordinal,
            values: FixedValues {
                values: self.values.map(Q155::value),
                raw_values: (self.values.map(Q155::raw)).map(Into::into),
            },
            discriminator: (self.position.discriminator()).into(),
            payload_offset: self.position.offset(),
            value_payload_offsets: self.position.value_offsets(),
            source_offset: self.source_offset,
            value_source_offsets: self.value_source_offsets,
        }
        .serialize(serializer)
    }
}

impl Serialize for FeatureSketchPayloadFixedPair {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        FixedPairRef {
            id: &self.id,
            operation_label: &self.operation_label,
            datum_csys_payload: None,
            construction_payload: Some(&self.construction_payload),
            ordinal: self.ordinal,
            values: FixedValues {
                values: self.values.map(SketchScaledAtom::value),
                raw_values: (self.values.map(SketchScaledAtom::raw)).map(Into::into),
            },
            discriminator: (self.position.discriminator()).into(),
            payload_offset: self.position.offset(),
            value_payload_offsets: self.position.value_offsets(),
            source_offset: self.source_offset,
            value_source_offsets: self.value_source_offsets,
        }
        .serialize(serializer)
    }
}

impl Serialize for FeatureSketchPayloadMixedPair {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        FixedPairRef {
            id: &self.id,
            operation_label: &self.operation_label,
            datum_csys_payload: None,
            construction_payload: Some(&self.construction_payload),
            ordinal: self.ordinal,
            values: &self.scalars,
            discriminator: (self.position.discriminator()).into(),
            payload_offset: self.position.offset(),
            value_payload_offsets: self.position.value_offsets(),
            source_offset: self.source_offset,
            value_source_offsets: self.value_source_offsets,
        }
        .serialize(serializer)
    }
}

#[cfg(test)]
mod tests {
    use super::super::FeatureSketchPayloadFixedPair;
    use super::super::PairPosition;
    use super::super::SketchScaledAtom;
    use crate::om::scalar_pair::SketchPairForm;
    use crate::test_support::test_wire::with_member;
    use cadmpeg_core::serde_erase::json;

    #[test]
    fn fixed_pair_wire_rejects_unknown_framing_and_inconsistent_offsets() {
        let pair = FeatureSketchPayloadFixedPair {
            id: "pair".into(),
            operation_label: "operation".into(),
            construction_payload: "payload".into(),
            ordinal: 0,
            values: [SketchScaledAtom::from_raw([0; 7]); 2],
            position: PairPosition::new(SketchPairForm::Legacy, 20).unwrap(),
            source_offset: 1020,
            value_source_offsets: [1028, 2037],
        };
        let wire = json::to_value(&pair).unwrap();
        assert_eq!(
            json::from_value::<FeatureSketchPayloadFixedPair>(wire.clone()).unwrap(),
            pair
        );
        for (field, invalid) in [
            ("discriminator", cadmpeg_core::json!("04")),
            ("value_payload_offsets", cadmpeg_core::json!([28, 38])),
            ("payload_offset", cadmpeg_core::json!(u64::MAX)),
        ] {
            let error = json::from_value::<FeatureSketchPayloadFixedPair>(with_member(
                &wire, field, invalid,
            ))
            .unwrap_err();
            assert!(error.to_string().contains(field), "{error}");
        }
    }
}
