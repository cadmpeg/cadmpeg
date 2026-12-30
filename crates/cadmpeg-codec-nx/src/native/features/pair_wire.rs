// SPDX-License-Identifier: Apache-2.0
//! Tests for closed scalar-pair wire framing.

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
