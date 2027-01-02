use super::{read, Sources};
use crate::design::components::paths::LocalOccurrencePaths;
use crate::design::components::ComponentInserts;
use crate::loss::F3dLossCode;
use cadmpeg_core::serde_erase::json;
use cadmpeg_f3d_native::records::feature::scope::{
    DesignFeatureKind, DesignParameterScope, DesignScopePayloadMut,
};
use cadmpeg_ir::products::Occurrence;
use cadmpeg_ir::report::loss::LossNote;

fn scope() -> DesignParameterScope {
    let mut scope = DesignParameterScope::try_empty(
        "f3d:Design/BulkStream.dat:design-parameter-scope#30",
        DesignFeatureKind::ComponentInsert,
        30,
    )
    .unwrap();
    if let DesignScopePayloadMut::ComponentInsert(payload) = scope.payload_mut() {
        payload.unresolved_placement = Some(json::from_slice(br#"{"occurrence_identity":19,"matrix":{"offset":54,"value":[[0,-1,0,2.5],[1,0,0,-4],[0,0,1,7],[0,0,0,1]]}}"#).unwrap());
    }
    scope
}

pub(crate) fn placed(
    scopes: &mut [DesignParameterScope],
    paths: &LocalOccurrencePaths,
    occurrences: &[Occurrence],
) -> Vec<LossNote> {
    let timeline = scopes.iter().map(|scope| scope.id.clone()).collect();
    read(
        scopes,
        &timeline,
        &Sources {
            references: &[],
            paths,
            carriers: &[],
            occurrences,
        },
    )
}

#[test]
fn authored_partial_insert_retains_placement_and_an_unresolved_source() {
    let scope = scope();
    let scopes = std::slice::from_ref(&scope);
    let timelines = crate::design::test_support::synthetic_feature_timelines(scopes);
    let decision = ComponentInserts::decide(
        scopes,
        crate::design::test_support::order_of(&timelines),
        &[],
    );
    let (definitions, occurrences) = decision.unresolved_occurrences().unwrap();
    assert_eq!(occurrences.len(), 1);
    let occurrence = &occurrences[0];
    assert!(decision.occurrence(&scope.id).is_none());
    assert_eq!(definitions.len(), 1);
    assert_eq!(occurrence.prototype, definitions[0].id);
    assert_eq!(
        definitions[0].unstated,
        Some(cadmpeg_ir::topology::Unstated::Members)
    );
    assert_eq!(
        definitions[0].storage,
        cadmpeg_ir::products::Storage::External(cadmpeg_ir::ExternalDocument::default())
    );
    assert_eq!(
        occurrence
            .native_ref
            .as_ref()
            .map(cadmpeg_ir::ids::Identity::as_str),
        Some(scope.id.as_str())
    );
    assert_eq!(
        occurrence.transform.unwrap().rows(),
        [
            [0.0, -1.0, 0.0, 25.0],
            [1.0, 0.0, 0.0, -40.0],
            [0.0, 0.0, 1.0, 70.0],
            [0.0, 0.0, 0.0, 1.0]
        ]
    );
    assert_eq!(
        decision
            .losses()
            .iter()
            .map(|loss| &loss.code)
            .collect::<Vec<_>>(),
        [
            &F3dLossCode::ComponentInsertLegacyFrameAssumed.kind(),
            &F3dLossCode::ComponentInsertContainerAssumed.kind(),
        ]
    );
    let mut placed_scope = [scope.clone()];
    let losses = placed(
        &mut placed_scope,
        &LocalOccurrencePaths::default(),
        &occurrences,
    );
    let placed = placed_scope[0].placed_occurrences.as_ref().unwrap();
    assert!(placed.complete());
    assert_eq!(
        placed.occurrences.as_slice(),
        std::slice::from_ref(&occurrence.id)
    );
    assert_eq!(losses.len(), 1);
    assert_eq!(
        losses[0].code,
        F3dLossCode::FeatureComponentInsertMembershipAssumed.kind()
    );
}

#[test]
fn repeated_native_tokens_keep_per_scope_occurrences_with_membership_assumptions() {
    let first = scope();
    let mut second = first.clone();
    second.id = "f3d:Design/BulkStream.dat:design-parameter-scope#31".to_owned();
    second
        .try_edit(|draft| {
            draft.record_index = 31;
            draft.feature_ordinal = std::num::NonZeroU32::new(2).unwrap();
        })
        .unwrap();
    let scopes = [first, second];
    let timelines = crate::design::test_support::synthetic_feature_timelines(&scopes);
    let decision = ComponentInserts::decide(
        &scopes,
        crate::design::test_support::order_of(&timelines),
        &[],
    );
    let occurrences = decision.unresolved_occurrences().unwrap().1;
    assert_eq!(occurrences.len(), 2);
    assert_ne!(occurrences[0].id, occurrences[1].id);
    for (scope, occurrence) in scopes.iter().zip(occurrences) {
        let mut scopes = [scope.clone()];
        let losses = placed(
            &mut scopes,
            &LocalOccurrencePaths::default(),
            std::slice::from_ref(&occurrence),
        );
        assert_eq!(
            scopes[0].placed_occurrences.as_ref().unwrap().occurrences,
            [occurrence.id]
        );
        assert_eq!(
            losses[0].code,
            F3dLossCode::FeatureComponentInsertMembershipAssumed.kind()
        );
        assert!(losses[0].message.contains("per-scope membership assumed"));
    }
}

#[test]
fn undecoded_derived_prefix_retains_ordered_relation_members() {
    let mut scope = DesignParameterScope::try_empty(
        "f3d:Design/BulkStream.dat:design-parameter-scope#30",
        DesignFeatureKind::DerivedInstance,
        30,
    )
    .unwrap();
    scope
        .try_edit(|draft| {
            draft.reference_members =
                cadmpeg_f3d_native::records::identity::ReferenceRun::from_columns(
                    vec![20, 21],
                    vec![
                        draft.reference_count_offset + 5,
                        draft.reference_count_offset + 16,
                    ],
                    "reference_members",
                )
                .unwrap();
            draft.layout_fixture_references();
            draft.paired_byte_offset += 32;
            draft.frame_length += 32;
            draft.layout_fixture_tail();
        })
        .unwrap();
    let mut scopes = [scope];
    let losses = placed(&mut scopes, &LocalOccurrencePaths::default(), &[]);
    let stored = scopes[0].placed_occurrences.as_ref().unwrap();
    assert!(stored.occurrences.is_empty());
    assert_eq!(stored.unjoined, [20, 21]);
    assert_eq!(losses.len(), 1);
    assert_eq!(
        losses[0].code,
        F3dLossCode::FeatureDerivedInstanceComponentInsertAssumed.kind()
    );
}

#[test]
fn a_component_pattern_places_its_seeds_and_then_the_copies_of_each_instance() {
    use cadmpeg_f3d_native::records::feature::patterns::{
        DesignComponentPatternCopy, DesignComponentPatternInstance, DesignComponentPatternRun,
    };
    use cadmpeg_f3d_native::records::mesh::DesignOccurrenceKey;
    let key = |digit: u32| {
        DesignOccurrenceKey::try_from(format!("aaaaaaaa-bbbb-4ccc-8ddd-{digit:012}")).unwrap()
    };
    let instance = |stored: u32, copies: [u32; 2]| DesignComponentPatternInstance {
        key: stored,
        copies: copies
            .map(|copy| DesignComponentPatternCopy {
                step_record_index: 800 + copy,
                occurrence_guid: key(copy),
            })
            .to_vec(),
    };
    let id = |digit: u32| crate::record_ids::neutral_component_occurrence_id(&key(digit));
    let mut scope = DesignParameterScope::try_empty(
        "f3d:Design/BulkStream.dat:design-parameter-scope#40",
        DesignFeatureKind::CPattern,
        40,
    )
    .unwrap();
    scope.component_pattern = Some(DesignComponentPatternRun {
        seeds: vec![key(1), key(2)],
        instances: vec![instance(2, [3, 4]), instance(3, [5, 6])],
        unlisted_steps: Vec::new(),
    });
    let projected = |digits: &[u32]| {
        digits
            .iter()
            .map(|digit| Occurrence::new(id(*digit), crate::tree::file_root_id(), None))
            .collect::<Vec<_>>()
    };
    let paths = LocalOccurrencePaths::default();
    let mut scopes = [scope];
    assert!(placed(&mut scopes, &paths, &projected(&[6, 5, 4, 3, 2, 1])).is_empty());
    let held = scopes[0].placed_occurrences.as_ref().unwrap();
    assert!(held.complete());
    assert_eq!(held.occurrences, [1, 2, 3, 4, 5, 6].map(id));

    placed(&mut scopes, &paths, &projected(&[1, 2, 3, 4, 5]));
    let held = scopes[0].placed_occurrences.as_ref().unwrap();
    assert_eq!(held.occurrences, [1, 2].map(id));
    assert_eq!(held.unjoined, [803, 804, 805, 806]);

    placed(&mut scopes, &paths, &projected(&[2, 3, 4, 5, 6]));
    assert!(scopes[0].placed_occurrences.is_none());
}
