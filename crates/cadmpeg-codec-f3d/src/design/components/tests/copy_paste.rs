// SPDX-License-Identifier: Apache-2.0

use super::{
    carrier, identity_matrix, placed, DesignComponentOccurrence, DesignParameterScope, Occurrence,
    DOCUMENT_ROOT, STREAM,
};
use crate::records::feature::occurrence_transfer::{
    DesignOccurrenceTransfer, DesignOccurrenceTransferMode, DesignOccurrenceTransferSource,
    DesignPasteOwner,
};

const COPY: &str = "00000000-0000-4000-8000-000000000345";

fn translated(x: f64) -> [[f64; 4]; 4] {
    let mut transform = identity_matrix();
    transform[0][3] = x;
    transform
}

fn copy_scope(target: [[f64; 4]; 4]) -> DesignParameterScope {
    let mut scope = DesignParameterScope::empty(
        &format!("{STREAM}:design-parameter-scope#348"),
        crate::records::feature::scope::DesignFeatureKind::CopyPaste,
        348,
    );
    scope
        .try_edit(|draft| {
            draft.reference_members = crate::records::identity::ReferenceRun::unlocated(vec![346]);
            draft.layout_fixture_references();
        })
        .unwrap();
    scope.occurrence_transfer_intent = Some(
        crate::records::feature::occurrence_transfer::DesignOccurrenceTransferIntent {
            mode: crate::records::feature::occurrence_transfer::DesignOccurrenceTransferMode::Copy,
            relation_record_index: Some(346),
            occurrence_record_index: Some(345),
            component_record_index: Some(159),
            source_owner_component_record_index: None,
            target_owner_collection_record_index: None,
            target_owner_component_record_index: Some(159),
            source_transform: Some(target.try_into().unwrap()),
            target_transform: Some(target.try_into().unwrap()),
        },
    );
    scope
}

fn strict_copy_scope(target: [[f64; 4]; 4]) -> DesignParameterScope {
    let mut scope = copy_scope(target);
    scope.occurrence_transfer = Some(DesignOccurrenceTransfer {
        relation_record_index: 346,
        occurrence_record_index: 345,
        component_record_index: 159,
        target_owner: DesignPasteOwner {
            collection: 27,
            context: 26,
            component: 159,
        },
        target_transform: target.try_into().unwrap(),
        target_transform_offset: Some(
            scope.byte_offset() + u64::try_from(crate::layout::copy_paste_prefix::LEN).unwrap(),
        ),
        source: DesignOccurrenceTransferSource::Copy {
            source_transform: target.try_into().unwrap(),
            source_transform_offset: scope.byte_offset()
                + u64::try_from(crate::layout::copy_paste_prefix::SOURCE_TRANSFORM).unwrap(),
        },
    });
    scope
}

fn cut_scope(target: [[f64; 4]; 4]) -> DesignParameterScope {
    let mut scope = DesignParameterScope::empty(
        &format!("{STREAM}:design-parameter-scope#348"),
        crate::records::feature::scope::DesignFeatureKind::try_from("CutPaste".to_owned()).unwrap(),
        348,
    );
    scope
        .try_edit(|draft| {
            draft.reference_members = crate::records::identity::ReferenceRun::unlocated(vec![346]);
            draft.layout_fixture_references();
        })
        .unwrap();
    scope.occurrence_transfer_intent = Some(
        crate::records::feature::occurrence_transfer::DesignOccurrenceTransferIntent {
            mode:
                crate::records::feature::occurrence_transfer::DesignOccurrenceTransferMode::Reparent,
            relation_record_index: Some(346),
            occurrence_record_index: Some(345),
            component_record_index: Some(159),
            source_owner_component_record_index: Some(160),
            target_owner_collection_record_index: None,
            target_owner_component_record_index: Some(159),
            source_transform: None,
            target_transform: Some(target.try_into().unwrap()),
        },
    );
    scope
}

fn copy() -> DesignComponentOccurrence {
    carrier(345, COPY, placed(2, translated(6.0)), DOCUMENT_ROOT)
}

fn product_occurrence(carrier: &DesignComponentOccurrence) -> Occurrence {
    let mut occurrence = Occurrence::new(
        crate::record_ids::neutral_component_occurrence_id(&carrier.occurrence_guid),
        crate::record_ids::neutral_component_id(&carrier.component_guid),
        cadmpeg_ir::transform::Transform::affine([
            [1.0, 0.0, 0.0, 60.0],
            [0.0, 1.0, 0.0, 0.0],
            [0.0, 0.0, 1.0, 0.0],
        ]),
    );
    occurrence.native_ref = cadmpeg_ir::native::native_record_id(carrier.id.clone());
    occurrence
}

fn round_trip(scope: &DesignParameterScope) -> DesignParameterScope {
    let wire = cadmpeg_core::serde_erase::json::to_value(scope).unwrap();
    cadmpeg_core::serde_erase::json::from_value(wire).unwrap()
}

#[test]
fn a_strict_copy_transfer_retains_its_source_records_and_placement() {
    let scope = round_trip(&strict_copy_scope(translated(6.0)));
    let intent = scope.occurrence_transfer_intent.as_ref().unwrap();
    let transfer = scope.occurrence_transfer.as_ref().unwrap();
    assert_eq!(intent.mode, DesignOccurrenceTransferMode::Copy);
    assert_eq!(intent.occurrence_record_index, Some(345));
    assert_eq!(intent.component_record_index, Some(159));
    assert_eq!(transfer.occurrence_record_index, 345);
    assert_eq!(transfer.component_record_index, 159);
    assert_eq!(transfer.target_owner.component, 159);
    let DesignOccurrenceTransferSource::Copy {
        source_transform, ..
    } = transfer.source
    else {
        panic!("copy source")
    };
    assert_eq!(source_transform, transfer.target_transform);
    assert_eq!(source_transform.rows()[0][3], 6.0);
    assert_eq!(intent.target_transform.unwrap(), transfer.target_transform);
}

#[test]
fn a_strict_copy_with_intent_joins_its_occurrence() {
    use crate::design::components::paths::LocalOccurrencePaths;
    use crate::design::components::placed::{read, Sources};
    let mut scopes = [strict_copy_scope(translated(6.0))];
    let carriers = [
        carrier(
            340,
            "00000000-0000-4000-8000-000000000340",
            placed(1, identity_matrix()),
            DOCUMENT_ROOT,
        ),
        copy(),
    ];
    let occurrence = product_occurrence(&carriers[1]);
    let timeline = scopes.iter().map(|scope| scope.id.clone()).collect();
    let sources = Sources {
        references: &[],
        paths: &LocalOccurrencePaths::default(),
        carriers: &carriers,
        occurrences: std::slice::from_ref(&occurrence),
    };
    read(&mut scopes, &timeline, &sources);
    assert_eq!(
        scopes[0].placed_occurrences.as_ref().unwrap().occurrences,
        [occurrence.id]
    );
}

#[test]
fn a_copy_transfer_keeps_placement_without_a_joined_occurrence() {
    let scope = round_trip(&copy_scope(translated(6.0)));
    let intent = scope.occurrence_transfer_intent.as_ref().unwrap();
    assert_eq!(intent.mode, DesignOccurrenceTransferMode::Copy);
    assert_eq!(intent.occurrence_record_index, Some(345));
    assert!(scope.occurrence_transfer.is_none());
    assert_eq!(intent.source_transform, intent.target_transform);
    assert_eq!(intent.target_transform.unwrap().rows()[0][3], 6.0);
}

#[test]
fn unreadable_copy_placements_stay_absent() {
    let mut scope = copy_scope(translated(6.0));
    let intent = scope.occurrence_transfer_intent.as_mut().unwrap();
    intent.source_transform = None;
    intent.target_transform = None;
    let scope = round_trip(&scope);
    let intent = scope.occurrence_transfer_intent.unwrap();
    assert_eq!(intent.source_transform, None);
    assert_eq!(intent.target_transform, None);
}

#[test]
fn a_copy_transfer_keeps_the_stream_that_qualifies_its_occurrence() {
    let scope = round_trip(&copy_scope(translated(6.0)));
    let primary = copy();
    let mut other_stream = copy();
    other_stream.id = "f3d:Other/BulkStream.dat:design-component-occurrence#345".into();
    let primary_occurrence = product_occurrence(&primary);
    assert_eq!(
        crate::ids::native_stream(&scope.id),
        crate::ids::native_stream(&primary.id)
    );
    assert_ne!(
        crate::ids::native_stream(&scope.id),
        crate::ids::native_stream(&other_stream.id)
    );
    assert_eq!(
        scope
            .occurrence_transfer_intent
            .unwrap()
            .occurrence_record_index,
        Some(primary.record_index)
    );
    assert_eq!(
        primary_occurrence
            .native_ref
            .as_ref()
            .map(cadmpeg_ir::ids::Identity::as_str),
        Some(primary.id.as_str())
    );
}

#[test]
fn a_cut_transfer_retains_its_owner_references_and_target_placement() {
    let scope = round_trip(&cut_scope(translated(6.0)));
    let intent = scope.occurrence_transfer_intent.as_ref().unwrap();
    assert_eq!(intent.mode, DesignOccurrenceTransferMode::Reparent);
    assert_eq!(intent.occurrence_record_index, Some(345));
    assert_eq!(intent.component_record_index, Some(159));
    assert_eq!(intent.source_owner_component_record_index, Some(160));
    assert_eq!(intent.target_owner_component_record_index, Some(159));
    assert!(intent.source_transform.is_none());
    assert_eq!(intent.target_transform.unwrap().rows()[0][3], 6.0);
}
