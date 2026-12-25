use super::{read, Sources};
use crate::design::components::paths::LocalOccurrencePaths;
use crate::design::components::ComponentInserts;
use crate::loss::F3dLossCode;
use crate::records::feature::scope::{
    DesignFeatureKind, DesignParameterScope, DesignScopePayloadMut,
};
use cadmpeg_core::serde_erase::json;
use cadmpeg_ir::products::Occurrence;
use cadmpeg_ir::report::loss::LossNote;

fn scope() -> DesignParameterScope {
    let mut scope = DesignParameterScope::empty(
        "f3d:Design/BulkStream.dat:design-parameter-scope#30",
        DesignFeatureKind::ComponentInsert,
        30,
    );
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
    let decision = ComponentInserts::decide(scopes, &timelines, &[]);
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
        cadmpeg_ir::products::Storage::External(cadmpeg_ir::products::ExternalDocument::default())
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
        [&F3dLossCode::ComponentInsertContainerAssumed.kind()]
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
fn an_insert_without_a_projected_occurrence_retains_native_membership() {
    let scope = scope();
    let mut scopes = [scope];
    let losses = placed(&mut scopes, &LocalOccurrencePaths::default(), &[]);
    let held = scopes[0].placed_occurrences.as_ref().unwrap();
    assert!(held.occurrences.is_empty());
    assert_eq!(held.unjoined, [30]);
    assert_eq!(
        losses[0].code,
        F3dLossCode::FeatureComponentInsertMembershipAssumed.kind()
    );
}

#[test]
fn a_scope_without_an_admitted_placement_keeps_its_current_definition() {
    let scope = DesignParameterScope::empty(
        "f3d:Design/BulkStream.dat:design-parameter-scope#40",
        DesignFeatureKind::ComponentInsert,
        40,
    );
    let mut scopes = [scope];
    assert!(placed(&mut scopes, &LocalOccurrencePaths::default(), &[]).is_empty());
    assert!(scopes[0].placed_occurrences.is_none());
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
    let decision = ComponentInserts::decide(&scopes, &timelines, &[]);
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
fn legacy_partial_insert_projection_names_its_membership_assumption() {
    for frame in [256, 257, 261, 267, 385, 389, 399] {
        let mut scope = scope();
        scope
            .try_edit(|draft| {
                draft.frame_length = frame;
                draft.paired_byte_offset = frame;
                draft.feature_ordinal_offset = match frame {
                    256 | 257 | 267 => 180,
                    261 => 184,
                    385 => 308,
                    389 | 399 => 312,
                    _ => panic!("unexpected branch"),
                };
                draft.kind_offset = draft.feature_ordinal_offset - 32;
                draft.reference_count_offset = match frame {
                    256 | 257 | 267 => 125,
                    261 => 129,
                    385 => 253,
                    389 | 399 => 257,
                    _ => panic!("unexpected branch"),
                };
                draft.reference_members = crate::records::identity::ReferenceRun::from_columns(
                    vec![20],
                    vec![draft.reference_count_offset + 5],
                    "reference_members",
                )
                .unwrap();
            })
            .unwrap();
        if let DesignScopePayloadMut::ComponentInsert(payload) = scope.payload_mut() {
            payload.unresolved_placement = Some(if frame == 385 {
                json::from_slice(br#"{"occurrence_identity":19,"matrix":{"offset":46,"value":[[0.6,-0.8,0,1],[0.8,0.6,0,2],[0,0,1,3],[0,0,0,1]]}}"#).unwrap()
            } else if frame >= 389 {
                json::from_slice(br#"{"occurrence_identity":19,"matrix":{"offset":50,"value":[[0.6,-0.8,0,1],[0.8,0.6,0,2],[0,0,1,3],[0,0,0,1]]}}"#).unwrap()
            } else {
                json::from_slice(br#"{"occurrence_identity":19}"#).unwrap()
            });
        }
        let scopes = std::slice::from_ref(&scope);
        let timelines = crate::design::test_support::synthetic_feature_timelines(scopes);
        let inserts = ComponentInserts::decide(scopes, &timelines, &[]);
        let (_, occurrences) = inserts.unresolved_occurrences().unwrap();
        assert_eq!(occurrences.len(), 1);
        let mut placed_scope = [scope.clone()];
        let losses = placed(
            &mut placed_scope,
            &LocalOccurrencePaths::default(),
            &occurrences,
        );
        assert_eq!(
            placed_scope[0]
                .placed_occurrences
                .as_ref()
                .unwrap()
                .occurrences,
            [occurrences[0].id.clone()]
        );
        assert_eq!(
            losses.iter().map(|loss| &loss.code).collect::<Vec<_>>(),
            [&F3dLossCode::FeatureComponentInsertMembershipAssumed.kind(),]
        );
    }
}

#[test]
fn a_paste_of_a_local_component_places_its_copy() {
    use crate::records::mesh::DesignOccurrenceKey;
    use crate::records::sketch_placement::SketchPlacementMatrix;
    let guid = |digit: &str| {
        let eight = digit.repeat(8);
        format!("{eight}-1111-4111-8111-{}", digit.repeat(12))
    };
    let mut scope = DesignParameterScope::empty(
        "f3d:Design/BulkStream.dat:design-parameter-scope#40",
        DesignFeatureKind::CopyPaste,
        40,
    );
    if let DesignScopePayloadMut::CopyPaste(slot) = scope.payload_mut() {
        *slot = Some(super::DesignCopyPasteComponentOperation {
            relation_record_index: 401,
            source_occurrence_record_index: 402,
            copied_occurrence_record_index: 403,
            component_guid: guid("1").try_into().unwrap(),
            source_occurrence_guid: guid("2").try_into().unwrap(),
            copied_occurrence_guid: guid("3").try_into().unwrap(),
            source_transform: SketchPlacementMatrix::IDENTITY,
            source_transform_offset: 0,
            copied_transform: SketchPlacementMatrix::IDENTITY,
            copied_transform_offset: 0,
        });
    }
    let mut scopes = [scope];
    let losses = placed(&mut scopes, &LocalOccurrencePaths::default(), &[]);
    assert!(losses.is_empty());
    assert_eq!(
        scopes[0].placed_occurrences.as_ref().unwrap().occurrences,
        [crate::record_ids::neutral_component_occurrence_id(
            &DesignOccurrenceKey::try_from(guid("3")).unwrap()
        )]
    );
}

#[test]
fn undecoded_derived_prefix_retains_ordered_relation_members() {
    let mut scope = DesignParameterScope::empty(
        "f3d:Design/BulkStream.dat:design-parameter-scope#30",
        DesignFeatureKind::DerivedInstance,
        30,
    );
    scope
        .try_edit(|draft| {
            draft.reference_members = crate::records::identity::ReferenceRun::from_columns(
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
    use crate::records::feature::patterns::{
        DesignComponentPatternCopy, DesignComponentPatternInstance, DesignComponentPatternRun,
    };
    use crate::records::mesh::DesignOccurrenceKey;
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
    let mut scope = DesignParameterScope::empty(
        "f3d:Design/BulkStream.dat:design-parameter-scope#40",
        DesignFeatureKind::CPattern,
        40,
    );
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

    // A copy that is no occurrence of the design leaves the seeds alone.
    placed(&mut scopes, &paths, &projected(&[1, 2, 3, 4, 5]));
    let held = scopes[0].placed_occurrences.as_ref().unwrap();
    assert_eq!(held.occurrences, [1, 2].map(id));
    assert_eq!(held.unjoined, [803, 804, 805, 806]);

    placed(&mut scopes, &paths, &projected(&[2, 3, 4, 5, 6]));
    assert!(scopes[0].placed_occurrences.is_none());
}
