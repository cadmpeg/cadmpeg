// SPDX-License-Identifier: Apache-2.0

use std::collections::BTreeMap;

use super::{native_losses, non_solid_derived_result_count, CLASS_ID};
use crate::feature::step_effects::StepEffect;
use crate::feature::{FeatureInventory, PmDcFeature, PmDcFeatureProperty};
use crate::pmdc::{PmDcReference, PmDcReferenceList};
use crate::test_support::reference_list::counted_list;
use cadmpeg_core::serde_erase::json;

fn list(marker: u16, refs: &[u32]) -> PmDcReferenceList {
    counted_list(
        marker,
        refs.iter()
            .copied()
            .map(PmDcReference::from_packed)
            .collect(),
    )
}

fn feature() -> PmDcFeature {
    json::from_value(cadmpeg_core::json!({
        "id": "inventor:pmdc:feature#generated-0",
        "segment_token": "generated", "record_ordinal": 0,
        "type_id": "914d8790d011f8d10008cabc0663dc09", "save_version_major": 19,
        "header": {"header_value": 0, "header_id": 0, "next": {"index": 0, "qualified": false},
            "flags": 0, "context": {"index": 0, "qualified": false}, "source_index": 1},
        "state": 0, "outline_value": 0, "value": 0,
        "properties": list(2, &[0x8000_0002])
    }))
    .expect("feature")
}

fn properties() -> Vec<PmDcFeatureProperty> {
    [
        (1, "ae70680ed14a1e86d76248b03c2a96e1", cadmpeg_core::json!({
            "form": "references", "family": "object_collection", "items": list(2, &[0x8000_0003])
        })),
        (2, "474d8790d011f8d10008cabc0663dc09", cadmpeg_core::json!({
            "form": "surface_body", "body": {"index": 1, "qualified": false}
        })),
    ].into_iter().map(|(ordinal, type_id, kind)| {
        json::from_value(cadmpeg_core::json!({
            "id": format!("inventor:pmdc:feature-property#generated-{ordinal}"),
            "segment_token": "generated", "record_ordinal": ordinal,
            "type_id": type_id, "save_version_major": 19,
            "header": {"header_value": 0, "header_id": 0, "next": {"index": 0, "qualified": false},
                "flags": 0, "context": {"index": 0, "qualified": false}, "source_index": ordinal + 1},
            "kind": kind
        })).expect("property")
    }).collect()
}

fn inventory(derived: bool) -> FeatureInventory {
    let mut inv = FeatureInventory {
        features: vec![feature()],
        properties: properties(),
        ..FeatureInventory::default()
    };
    let label = |ordinal: u32, class: super::ClassId| {
        json::from_value(cadmpeg_core::json!({
        "id": format!("inventor:pmdc:feature-label#generated-{ordinal}"),
        "segment_token": "generated", "record_ordinal": ordinal,
        "type_id": "2ba4482bd2115864600074b79b49ebb0", "save_version_major": 19,
        "header": {"header_value": 0, "header_id": 0, "values": [0,0],
            "owner": {"index": if class == CLASS_ID { 1 } else { 6 }, "qualified": true}, "parent": {"index": 0, "qualified": false},
            "next": {"index": 0, "qualified": false}},
        "index": 1, "name": "", "class_id": class,
        "participants": list(2, &[])
    })).expect("label")
    };
    inv.labels.push(label(3, CLASS_ID));
    if derived {
        inv.labels.push(label(4, crate::feature::derived::CLASS_ID));
    }
    inv
}

fn feature_at(ordinal: u32, references: &[u32]) -> PmDcFeature {
    let source = feature();
    let mut payload = (*source).clone();
    payload.properties = list(2, references);
    crate::record_identity::Located::new(
        payload,
        source.identity.type_id.clone(),
        source.identity.segment_token.clone(),
        ordinal,
    )
}

fn class_label(
    ordinal: u32,
    owner: u32,
    class: super::ClassId,
) -> crate::feature::PmDcFeatureLabel {
    json::from_value(cadmpeg_core::json!({
        "id": format!("inventor:pmdc:feature-label#generated-{ordinal}"),
        "segment_token": "generated", "record_ordinal": ordinal,
        "type_id": "2ba4482bd2115864600074b79b49ebb0", "save_version_major": 19,
        "header": {"header_value": 0, "header_id": 0, "values": [0, 0],
            "owner": {"index": owner, "qualified": true},
            "parent": {"index": 0, "qualified": false},
            "next": {"index": 0, "qualified": false}},
        "index": 1, "name": "", "class_id": class,
        "participants": list(2, &[])
    }))
    .expect("label")
}

/// Derived feature at ordinal 0, Tagging feature at `tag_ordinal`.
/// Slot 1 of the derived feature and the collection member are property ordinal 2.
fn derived_then_tag(tag_ordinal: u32) -> FeatureInventory {
    FeatureInventory {
        features: vec![
            feature_at(0, &[0x8000_0004, 0x8000_0003]),
            feature_at(tag_ordinal, &[0x8000_0002]),
        ],
        properties: properties(),
        labels: vec![
            class_label(20, 1, crate::feature::derived::CLASS_ID),
            class_label(21, tag_ordinal + 1, CLASS_ID),
        ],
        ..FeatureInventory::default()
    }
}

fn count_of(inventory: &FeatureInventory, ordinal: u32, effect: Option<StepEffect>) -> usize {
    let mut effects = BTreeMap::new();
    if let Some(effect) = effect {
        let id = inventory
            .features
            .iter()
            .find(|feature| feature.identity.record_ordinal == ordinal)
            .expect("feature")
            .id();
        effects.insert(id, effect);
    }
    non_solid_derived_result_count(inventory, &effects)
}

#[test]
fn tagging_derived_result_closes_only_when_the_step_touches_no_part_solid() {
    let closed = derived_then_tag(1);
    assert_eq!(
        count_of(&closed, 1, Some(StepEffect::NoPartSolidTouched)),
        1
    );
    for effect in [
        StepEffect::MakesOrRemovesPartSolid,
        StepEffect::ChangesSolid,
        StepEffect::AttributesOnly,
    ] {
        assert_eq!(count_of(&closed, 1, Some(effect)), 0, "{effect:?}");
    }
    assert_eq!(count_of(&closed, 1, None), 0);
    // The effect belongs to the derived feature, not the Tagging feature.
    assert_eq!(
        count_of(&closed, 0, Some(StepEffect::NoPartSolidTouched)),
        0
    );
    let notes = native_losses(&closed);
    assert_eq!(notes.len(), 1);
    assert_eq!(notes[0].code.local_code(), "feature.derived-tagging-native");

    let mut between = derived_then_tag(2);
    between.features.push(feature_at(1, &[0x8000_0002]));
    assert_eq!(
        count_of(&between, 2, Some(StepEffect::NoPartSolidTouched)),
        0
    );

    let mut two_members = derived_then_tag(1);
    let mut wire = json::to_value(&two_members.properties[0]).expect("wire");
    wire["kind"] = cadmpeg_core::json!({
        "form": "references",
        "family": "object_collection",
        "items": list(2, &[0x8000_0003, 0x8000_0004])
    });
    two_members.properties[0] = json::from_value(wire).expect("collection");
    assert_eq!(
        count_of(&two_members, 1, Some(StepEffect::NoPartSolidTouched)),
        0
    );

    let mut no_derived = derived_then_tag(1);
    no_derived
        .labels
        .retain(|label| label.class_id() != crate::feature::derived::CLASS_ID);
    assert_eq!(
        count_of(&no_derived, 1, Some(StepEffect::NoPartSolidTouched)),
        0
    );

    let mut participants = derived_then_tag(1);
    participants
        .labels
        .iter_mut()
        .find(|label| label.class_id() == CLASS_ID)
        .expect("tag")
        .edit(|payload| payload.participants = list(2, &[0x8000_0005]));
    assert_eq!(
        count_of(&participants, 1, Some(StepEffect::NoPartSolidTouched)),
        0
    );

    let mut two_derived = derived_then_tag(1);
    two_derived
        .features
        .push(feature_at(3, &[0x8000_0004, 0x8000_0003]));
    two_derived
        .labels
        .push(class_label(22, 4, crate::feature::derived::CLASS_ID));
    assert_eq!(
        count_of(&two_derived, 1, Some(StepEffect::NoPartSolidTouched)),
        0
    );

    // Tagging before the derived feature.
    let reversed = FeatureInventory {
        features: vec![
            feature_at(0, &[0x8000_0002]),
            feature_at(1, &[0x8000_0004, 0x8000_0003]),
        ],
        properties: properties(),
        labels: vec![
            class_label(21, 1, CLASS_ID),
            class_label(20, 2, crate::feature::derived::CLASS_ID),
        ],
        ..FeatureInventory::default()
    };
    assert_eq!(
        count_of(&reversed, 0, Some(StepEffect::NoPartSolidTouched)),
        0
    );

    // A derived label with no derived feature record does not close.
    assert_eq!(
        count_of(&inventory(true), 0, Some(StepEffect::NoPartSolidTouched)),
        0
    );
}
