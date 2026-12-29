// SPDX-License-Identifier: Apache-2.0
use super::*;
use crate::feature::tests::{reference_list, test_feature, test_property};
use std::collections::HashMap;

fn types() -> HashMap<u32, &'static str> {
    const WRAPPER_TYPE_ID: &str = "474d8790d011f8d10008cabc0663dc09";
    const FACE_ITEM_TYPE_ID: &str = "ccb59f50d1114f6b0008a1ba32a3dc09";
    HashMap::from([
        (30, FACE_ITEM_TYPE_ID),
        (31, FACE_ITEM_TYPE_ID),
        (33, WRAPPER_TYPE_ID),
    ])
}

fn boolean(ordinal: u32, value: bool) -> PmDcFeatureProperty {
    test_property(
        ordinal,
        PmDcFeaturePropertyKind::Boolean {
            name: String::new(),
            name_value: 0,
            value,
        },
    )
}

fn properties(slot_1: bool, slot_2: bool) -> Vec<PmDcFeatureProperty> {
    vec![
        test_property(
            20,
            PmDcFeaturePropertyKind::References {
                family: PmDcFeatureReferenceFamily::FaceCollection,
                items: reference_list(&[31, 32]),
            },
        ),
        boolean(21, slot_1),
        boolean(22, slot_2),
        test_property(
            23,
            PmDcFeaturePropertyKind::References {
                family: PmDcFeatureReferenceFamily::BodySelection,
                items: reference_list(&[34]),
            },
        ),
    ]
}

fn source() -> PmDcFeature {
    test_feature(0, 4, &[(0, 20), (1, 21), (2, 22), (3, 23)])
}

fn read(
    source: &PmDcFeature,
    properties: &[PmDcFeatureProperty],
) -> Result<Operation, &'static str> {
    let types = types();
    operation(
        source,
        |reference| {
            properties
                .iter()
                .find(|p| Some(p.identity.record_ordinal) == reference.record_ordinal())
        },
        |ordinal| types.get(&ordinal).copied(),
    )
}

#[test]
fn a_complete_record_states_its_face_collection_for_every_boolean_pair() {
    for (slot_1, slot_2) in [(false, false), (true, false), (false, true)] {
        let properties = properties(slot_1, slot_2);
        let operation = read(&source(), &properties).expect("DeleteFace operation");
        assert!(matches!(
            operation,
            Operation::DeleteFaces { faces: FaceRead::Native(faces) }
                if faces == properties[0].id()
        ));
    }
}

#[test]
fn a_record_with_an_operand_of_another_kind_is_refused() {
    for slot in 0..4 {
        let mut properties = properties(false, false);
        properties[slot].edit(|payload| {
            payload.kind = PmDcFeaturePropertyKind::SurfaceBody {
                body: PmDcReference::from_packed(0),
            };
        });
        assert!(read(&source(), &properties).is_err(), "slot {slot}");
    }
}
