// SPDX-License-Identifier: Apache-2.0

use super::{
    carrier, identity_matrix, placed, DesignComponentOccurrence, DesignParameterScope, Occurrence,
    DOCUMENT_ROOT, STREAM,
};

const COPY: &str = "00000000-0000-4000-8000-000000000345";

fn translated(x: f64) -> [[f64; 4]; 4] {
    let mut transform = identity_matrix();
    transform[0][3] = x;
    transform
}

fn transfer_scope(
    kind: cadmpeg_f3d_native::records::feature::scope::DesignFeatureKind,
    intent: cadmpeg_f3d_native::records::feature::occurrence_transfer::DesignOccurrenceTransferIntent,
) -> DesignParameterScope {
    let mut scope =
        DesignParameterScope::try_empty(&format!("{STREAM}:design-parameter-scope#348"), kind, 348)
            .unwrap();
    scope
        .try_edit(|draft| {
            draft.reference_members =
                cadmpeg_f3d_native::records::identity::ReferenceRun::unlocated(vec![346]);
            draft.layout_fixture_references();
        })
        .unwrap();
    scope.occurrence_transfer_intent = Some(intent);
    scope
}

fn copy_scope(target: [[f64; 4]; 4]) -> DesignParameterScope {
    transfer_scope(
        cadmpeg_f3d_native::records::feature::scope::DesignFeatureKind::CopyPaste,
        cadmpeg_f3d_native::records::feature::occurrence_transfer::DesignOccurrenceTransferIntent {
            mode: cadmpeg_f3d_native::records::feature::occurrence_transfer::DesignOccurrenceTransferMode::Copy,
            relation_record_index: Some(346),
            occurrence_record_index: Some(345),
            component_record_index: Some(159),
            source_owner_component_record_index: None,
            target_owner_collection_record_index: None,
            target_owner_component_record_index: Some(159),
            source_transform: Some(target.try_into().unwrap()),
            target_transform: Some(target.try_into().unwrap()),
        },
    )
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

fn joined(
    scope: DesignParameterScope,
    references: &[cadmpeg_f3d_native::records::xref::XrefReference],
    carriers: &[DesignComponentOccurrence],
    occurrences: &[Occurrence],
) -> (Option<Vec<cadmpeg_ir::ids::OccurrenceId>>, bool) {
    use crate::design::components::paths::LocalOccurrencePaths;
    use crate::design::components::placed::{read, Sources};
    let mut scopes = [scope];
    let timeline = scopes.iter().map(|scope| scope.id.clone()).collect();
    let losses = read(
        &mut scopes,
        &timeline,
        &Sources {
            references,
            paths: &LocalOccurrencePaths::default(),
            carriers,
            occurrences,
        },
    );
    let feature = crate::record_ids::neutral_feature_id(&scopes[0]);
    for loss in &losses {
        assert_eq!(
            loss.code,
            crate::loss::F3dLossCode::FeatureDesignOperandOmitted.kind()
        );
        assert!(loss.message.contains(feature.as_str()));
        assert!(loss.message.contains("the pasted placement"));
    }
    assert!(losses.len() <= 1);
    let [scope] = scopes;
    let placed = scope.placed_occurrences.map(|placed| {
        assert!(placed.complete());
        placed.occurrences
    });
    (placed, !losses.is_empty())
}

#[test]
fn a_copy_joins_the_occurrence_of_its_relation_alone() {
    let carriers = [copy()];
    let occurrence = product_occurrence(&carriers[0]);
    let copied = Some(vec![occurrence.id.clone()]);
    let occurrences = std::slice::from_ref(&occurrence);
    let scope = copy_scope(translated(6.0));
    for stated in [scope.clone(), copy_scope(translated(6.0_f64.next_up()))] {
        assert_eq!(
            joined(stated, &[], &carriers, occurrences),
            (copied.clone(), false)
        );
    }

    assert_eq!(
        joined(copy_scope(translated(1.0)), &[], &carriers, occurrences),
        (copied.clone(), true)
    );
    let mut unplaced = scope.clone();
    let intent = unplaced.occurrence_transfer_intent.as_mut().unwrap();
    intent.source_transform = None;
    intent.target_transform = None;
    assert_eq!(
        joined(unplaced, &[], &carriers, occurrences),
        (copied, true)
    );

    let mut unrelated = scope.clone();
    let intent = unrelated.occurrence_transfer_intent.as_mut().unwrap();
    intent.occurrence_record_index = None;
    intent.component_record_index = None;
    assert_eq!(
        joined(unrelated, &[], &carriers, occurrences),
        (None, false)
    );

    let mut other_component = scope.clone();
    let intent = other_component.occurrence_transfer_intent.as_mut().unwrap();
    intent.component_record_index = Some(160);
    assert_eq!(
        joined(other_component, &[], &carriers, occurrences),
        (None, false)
    );

    let mut second = copy();
    second.id = format!("{STREAM}:design-component-occurrence#999");
    assert_eq!(
        joined(scope.clone(), &[], &[copy(), second], occurrences),
        (None, false)
    );

    let copies = ["left", "right"].map(|instance| {
        let parent =
            cadmpeg_ir::ids::OccurrenceId::mint(format!("f3d:model:occurrence#{instance}"))
                .unwrap();
        let mut copy = occurrence.clone();
        copy.id = cadmpeg_f3d_native::ids::nested_occurrence_id(&parent, &occurrence.id);
        copy
    });
    assert_eq!(
        joined(scope.clone(), &[], &carriers, &copies),
        (Some(vec![copies[0].id.clone()]), false)
    );

    let mut repeated = occurrence.clone();
    repeated.id = crate::record_ids::neutral_component_occurrence_id(
        &cadmpeg_f3d_native::records::mesh::DesignOccurrenceKey::try_from(
            "00000000-0000-4000-8000-000000000999".to_owned(),
        )
        .unwrap(),
    );
    assert_eq!(
        joined(scope, &[], &carriers, &[occurrence.clone(), repeated]),
        (None, false)
    );
}

#[test]
fn a_copy_of_an_external_component_joins_the_placement_of_its_document() {
    let mut occurrence = product_occurrence(&copy());
    let reference = |stream: &str, x: f64| {
        let mut reference = crate::test_support::placed_xref_reference(0, stream, 345);
        reference.transform = Some(translated(x).try_into().unwrap());
        reference
    };
    occurrence.native_ref = cadmpeg_ir::native::native_record_id(reference(STREAM, 6.0).id);
    let occurrences = std::slice::from_ref(&occurrence);
    let copied = Some(vec![occurrence.id.clone()]);
    for (stream, x, expected) in [
        (STREAM, 6.0, (copied.clone(), false)),
        (STREAM, 1.0, (copied, true)),
        ("f3d:Other/BulkStream.dat", 6.0, (None, false)),
    ] {
        assert_eq!(
            joined(
                copy_scope(translated(6.0)),
                &[reference(stream, x)],
                &[],
                occurrences
            ),
            expected
        );
    }

    let mut unplaced = reference(STREAM, 6.0);
    unplaced.transform = None;
    assert!(!joined(copy_scope(identity_matrix()), &[unplaced], &[], occurrences).1);
}
