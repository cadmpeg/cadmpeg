// SPDX-License-Identifier: Apache-2.0

use super::{has_record_form, node_kind, CLASS_ID, KIND, NULL_SLOTS, PROPERTY_COUNT};
use crate::feature::node::NodeKind;
use crate::feature::tests::{reference, reference_list, segment};
use crate::feature::PmDcFeature;
use crate::feature::{
    ClassId, PmDcFeatureLabel, PmDcFeatureLabelPayload, PmDcFeatureLabelPayloadWire,
    PmDcLinkedHeader, FEATURE_LABEL_TYPE,
};
use crate::pmdc::{PmDcListMetadata, PmDcReference, PmDcReferenceList};
use crate::record_identity::{Located, RecordTypeId};
use cadmpeg_core::serde_erase::json;

/// A feature record of `type_id` with property `marker`, a counted list of
/// `count`, and `references` (packed: bit 31 qualifies).
fn feature(type_id: &str, marker: u16, count: u32, references: &[u32]) -> PmDcFeature {
    let references = references
        .iter()
        .copied()
        .map(PmDcReference::from_packed)
        .collect::<Vec<_>>();
    json::from_value(cadmpeg_core::json!({
        "id": "inventor:pmdc:feature#synthetic-0",
        "segment_token": "synthetic", "record_ordinal": 0,
        "type_id": type_id,
        "save_version_major": 29,
        "header": {
            "header_value": 0, "header_id": 0,
            "next": PmDcReference::from_packed(0), "flags": 0,
            "context": PmDcReference::from_packed(0), "source_index": 1
        },
        "state": 0, "outline_value": 0,
        "properties": PmDcReferenceList::new(
            marker,
            Some(PmDcListMetadata::U32([count, 0])),
            references,
        )
        .expect("slots"),
        "value": 0
    }))
    .expect("feature")
}

const FEATURE_TYPE: &str = "914d8790d011f8d10008cabc0663dc09";

#[test]
fn the_test_feature_type_is_the_feature_record_type() {
    assert_eq!(
        crate::record_identity::RecordTypeId::from_bytes(crate::feature::FEATURE_TYPE).as_str(),
        FEATURE_TYPE
    );
}

/// The 21 slots of the record form: null at the null slots, a qualified
/// reference elsewhere.
fn form_slots() -> Vec<u32> {
    (0..PROPERTY_COUNT)
        .map(|slot| {
            if NULL_SLOTS.contains(&slot) {
                0
            } else {
                0x8000_0000 | (100 + u32::try_from(slot).expect("slot"))
            }
        })
        .collect()
}

#[test]
fn the_face_draft_record_form_is_exact() {
    let slots = form_slots();
    assert!(has_record_form(&feature(FEATURE_TYPE, 2, 21, &slots)));

    assert!(!has_record_form(&feature(
        "924d8790d011f8d10008cabc0663dc09",
        2,
        21,
        &slots
    )));
    assert!(!has_record_form(&feature(FEATURE_TYPE, 3, 21, &slots)));
    assert!(!has_record_form(&feature(FEATURE_TYPE, 2, 20, &slots)));
    assert!(!has_record_form(&feature(
        FEATURE_TYPE,
        2,
        20,
        &slots[..20]
    )));

    let mut filled = slots.clone();
    filled[NULL_SLOTS[0]] = 0x8000_0001;
    assert!(!has_record_form(&feature(FEATURE_TYPE, 2, 21, &filled)));

    let mut emptied = slots.clone();
    emptied[0] = 0;
    assert!(!has_record_form(&feature(FEATURE_TYPE, 2, 21, &emptied)));

    let mut unqualified = slots;
    unqualified[0] = 100;
    assert!(!has_record_form(&feature(
        FEATURE_TYPE,
        2,
        21,
        &unqualified
    )));
}

/// A feature label named `name` of class `class_id`.
fn label(name: &str, class_id: ClassId) -> PmDcFeatureLabel {
    Located::new(
        PmDcFeatureLabelPayload::try_from(PmDcFeatureLabelPayloadWire {
            save_version_major: 19,
            header: PmDcLinkedHeader {
                header_value: 0,
                header_id: 0,
                values: [0; 2],
                flags_extension: None,
                owner: reference(1),
                parent: reference(0),
                next: reference(0),
            },
            index: 0,
            participants: reference_list(&[]),
            name: name.to_owned(),
            name_units: None,
            class_id: class_id.into(),
        })
        .expect("valid label fixture"),
        RecordTypeId::from_bytes(FEATURE_LABEL_TYPE),
        segment(),
        1,
    )
}

#[test]
fn the_class_and_record_form_decide_the_face_draft_and_the_label_name_does_not() {
    let form = feature(FEATURE_TYPE, 2, 21, &form_slots());
    let mut other_slots = form_slots();
    other_slots[0] = 0;
    let other_form = feature(FEATURE_TYPE, 2, 21, &other_slots);
    let face_draft = Some(NodeKind::Feature(KIND.to_owned()));

    for name in ["FaceDraft1", "Taper", ""] {
        assert_eq!(
            node_kind(Some(&label(name, CLASS_ID)), &form),
            face_draft,
            "{name}"
        );
    }
    assert_eq!(
        node_kind(Some(&label("FaceDraft1", CLASS_ID)), &other_form),
        None
    );
    assert_eq!(
        node_kind(
            Some(&label("FaceDraft1", crate::feature::EXTRUSION_CLASS_ID)),
            &form
        ),
        None
    );
    assert_eq!(node_kind(None, &form), None);
}

#[test]
fn each_face_draft_node_reports_the_assumed_family() {
    let record = feature(FEATURE_TYPE, 2, 21, &form_slots());
    let node = |kind| {
        crate::feature::node::Node::new(&record.identity, record.id(), 0, None, kind).expect("node")
    };
    let nodes = [
        node(NodeKind::Feature(KIND.to_owned())),
        node(NodeKind::Feature(format!("InventorClass:{CLASS_ID}"))),
    ];
    let losses = super::assumed_family_losses(crate::feature::node::Nodes {
        nodes: &nodes,
        operations: &crate::feature::operation::NO_OPERATIONS,
    });
    let [loss] = losses.as_slice() else {
        panic!("one assumed-family loss: {losses:?}");
    };
    assert_eq!(loss.code.local_code(), "feature.class-family-assumed");
    assert_eq!(
        loss.code,
        crate::loss::InventorLossCode::FeatureClassFamilyAssumed.kind()
    );
    assert!(loss.message.contains(&CLASS_ID.to_string()), "{loss:?}");
    assert!(loss.message.contains(nodes[0].id.as_str()), "{loss:?}");
    let unrecognized = crate::feature::unrecognized_class_losses(crate::feature::node::Nodes {
        nodes: &nodes,
        operations: &crate::feature::operation::NO_OPERATIONS,
    });
    let [other_form] = unrecognized.as_slice() else {
        panic!("one unrecognized-class loss: {unrecognized:?}");
    };
    assert!(
        other_form.message.contains(&format!(
            "Retained 1 feature(s) of unrecognized feature-label class {CLASS_ID} "
        )),
        "{other_form:?}"
    );
}
