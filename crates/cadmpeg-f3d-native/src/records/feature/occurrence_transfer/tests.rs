// SPDX-License-Identifier: Apache-2.0
use super::*;
use crate::records::feature::scope::DesignFeatureKind;
use crate::records::identity::ReferenceRun;
use cadmpeg_core::serde_erase::json;

fn scope() -> DesignParameterScope {
    let mut scope = DesignParameterScope::try_empty(
        "f3d:Design/BulkStream.dat:scope#1000",
        DesignFeatureKind::CopyPaste,
        21,
    )
    .unwrap();
    scope
        .try_edit(|draft| {
            draft.byte_offset = 1000;
            draft.frame_length = 525;
            draft.paired_byte_offset = 1525;
            draft.reference_count_offset = 1397;
            draft.reference_members = ReferenceRun::unlocated(vec![14]);
            draft.layout_fixture_references();
            draft.layout_fixture_tail();
        })
        .unwrap();
    scope.occurrence_transfer = Some(DesignOccurrenceTransfer {
        relation_record_index: 14,
        occurrence_record_index: 10,
        component_record_index: 11,
        target_owner: DesignPasteOwner {
            collection: 8,
            context: 6,
            component: 3,
        },
        target_transform: SketchPlacementMatrix::IDENTITY,
        target_transform_offset: Some(1190),
        source: DesignOccurrenceTransferSource::Copy {
            source_transform: SketchPlacementMatrix::IDENTITY,
            source_transform_offset: Some(1034),
        },
    });
    scope
}

fn intent_scope() -> DesignParameterScope {
    let mut scope = scope();
    scope.occurrence_transfer_intent = Some(DesignOccurrenceTransferIntent {
        mode: DesignOccurrenceTransferMode::Copy,
        relation_record_index: Some(14),
        occurrence_record_index: Some(10),
        component_record_index: Some(11),
        source_owner_component_record_index: None,
        target_owner_collection_record_index: None,
        target_owner_component_record_index: Some(3),
        source_transform: Some(SketchPlacementMatrix::IDENTITY),
        target_transform: Some(SketchPlacementMatrix::IDENTITY),
    });
    scope
}

#[test]
fn occurrence_transfer_links_require_existing_owners_and_prior_records() {
    let scope = scope();
    let value = scope.occurrence_transfer.as_ref().unwrap();
    assert!(value.links_valid(&scope, |index| Some(u64::from(index)), |_, _| true));
    for missing in [8, 10] {
        assert!(!value.links_valid(
            &scope,
            |index| (index != missing).then_some(u64::from(index)),
            |_, _| true
        ));
    }
    assert!(!value.links_valid(&scope, |_| Some(1000), |_, _| true));
    assert!(!value.links_valid(
        &scope,
        |index| Some(if index == 6 { 9 } else { u64::from(index) }),
        |_, _| true
    ));
    assert!(!value.links_valid(&scope, |index| Some(u64::from(index)), |_, _| false));
    assert!(!value.links_valid(
        &scope,
        |index| Some(if index == 10 { 15 } else { u64::from(index) }),
        |_, _| true
    ));
}

#[test]
fn a_transfer_collection_key_is_absent_or_an_index_and_refuses_null() {
    let scope = intent_scope();
    let mut wire = json::to_value(&scope).unwrap();
    assert!(wire["occurrence_transfer_intent"]
        .get("target_owner_collection_record_index")
        .is_none());
    assert!(json::from_value::<DesignParameterScope>(wire.clone()).is_ok());
    wire["occurrence_transfer_intent"]["target_owner_collection_record_index"] = 8.into();
    let admitted: DesignParameterScope = json::from_value(wire.clone()).unwrap();
    assert_eq!(
        admitted
            .occurrence_transfer_intent
            .unwrap()
            .target_owner_collection_record_index,
        Some(8)
    );
    wire["occurrence_transfer_intent"]["target_owner_collection_record_index"] =
        cadmpeg_core::json!(null);
    let error = json::from_value::<DesignParameterScope>(wire).unwrap_err();
    assert!(error
        .to_string()
        .contains("target_owner_collection_record_index"));
}

#[test]
fn paste_matrix_offsets_follow_the_form_of_the_prefix() {
    let scope = scope();
    let value = scope.occurrence_transfer.as_ref().unwrap();
    let valid = |source: Option<u64>, target: Option<u64>| {
        let mut value = value.clone();
        value.target_transform_offset = target;
        value.source = DesignOccurrenceTransferSource::Copy {
            source_transform: SketchPlacementMatrix::IDENTITY,
            source_transform_offset: source,
        };
        value.valid_for_scope(&scope)
    };
    for (source, target) in [
        (Some(1034), Some(1190)),
        (Some(1038), Some(1194)),
        (Some(1074), Some(1310)),
        (Some(1034), None),
        (None, Some(1062)),
        (None, Some(1066)),
        (None, Some(1182)),
        (None, None),
    ] {
        assert!(valid(source, target), "{source:?} {target:?}");
    }
    for (source, target) in [
        (Some(1034), Some(1194)),
        (Some(1035), None),
        (None, Some(1190)),
        (Some(999), None),
    ] {
        assert!(!valid(source, target), "{source:?} {target:?}");
    }
}
