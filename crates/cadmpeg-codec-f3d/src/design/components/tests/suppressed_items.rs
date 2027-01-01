// SPDX-License-Identifier: Apache-2.0
//! The suppression of the occurrences that a timeline item creates.

use cadmpeg_core::serde_erase::json;
use cadmpeg_ir::products::Occurrence;
use cadmpeg_ir::report::loss::LossKind;

use super::{
    carrier, component_insert_scope, derived_construction, guid, identity_matrix, placed,
    resolved_role_reference, DesignComponentOccurrence, DesignParameterScope, DOCUMENT_ROOT,
    STREAM,
};
use crate::design::components::suppressed::{state, Sources};
use crate::design::components::ComponentInserts;
use crate::design::decode::new_component::GROUP_TYPE;
use crate::design::test_support::synthetic_feature_timelines;
use crate::loss::F3dLossCode;
use cadmpeg_f3d_native::records::entity_header::{
    BaseTypeGuid, DesignFeatureTimeline, DesignTimelineFrame, DesignTimelineItemTail, SegmentType,
    SegmentTypeData,
};
use cadmpeg_f3d_native::records::feature::assembly_features::{
    DesignComponentInsertPlacement, DesignCopyPasteComponentOperation,
};
use cadmpeg_f3d_native::records::feature::new_component::DesignNewComponent;
use cadmpeg_f3d_native::records::feature::occurrence_transfer::{
    DesignOccurrenceTransferIntent, DesignOccurrenceTransferMode,
};
use cadmpeg_f3d_native::records::feature::patterns::{
    DesignRectangularPatternConstruction, DesignRectangularPatternConstructionWire,
    DesignRectangularPatternInstances,
};
use cadmpeg_f3d_native::records::feature::scope::{
    DesignFeatureKind, DesignScopePayloadMut, DesignScopeTailFlags,
};
use cadmpeg_f3d_native::records::identity::{Located, ReferenceRun};
use cadmpeg_f3d_native::records::xref::XrefReference;

const CREATED: &str = "00000000-0000-4000-8000-000000000345";
const GROUP: u32 = 500;

fn flags(suppressed: bool, rolled_back: bool) -> DesignScopeTailFlags {
    DesignScopeTailFlags {
        suppression: [false, suppressed],
        unevaluated: false,
        wide_state: None,
        state_offset: 0,
        no_result: suppressed,
        rolled_back,
        no_result_offset: 3,
        envelope_offset: None,
    }
}

/// A timeline of `items`, whose records store the tails.
fn timeline(items: &[(u32, DesignScopeTailFlags)]) -> DesignFeatureTimeline {
    let one = std::num::NonZeroU64::new(1).unwrap();
    DesignFeatureTimeline::try_new(
        cadmpeg_f3d_native::ids::native_design_feature_timeline_id_in_stream(STREAM, 0),
        DesignTimelineFrame::test_items(
            0,
            items
                .iter()
                .map(|(record, _)| Located {
                    value: u64::from(*record),
                    offset: 0,
                })
                .collect(),
        )
        .unwrap(),
        "256".to_owned().try_into().unwrap(),
        one,
        0,
        one,
    )
    .unwrap()
    .with_item_tails(
        items
            .iter()
            .map(|(record, flags)| DesignTimelineItemTail {
                record_index: u64::from(*record),
                flags: *flags,
                unlinked_derive: false,
                parameter_owner_record_indices: Vec::new(),
            })
            .collect(),
    )
    .unwrap()
}

fn created() -> DesignComponentOccurrence {
    carrier(345, CREATED, placed(2, identity_matrix()), DOCUMENT_ROOT)
}

fn occurrence(native: &str) -> Occurrence {
    let mut occurrence = Occurrence::new(
        crate::record_ids::neutral_component_occurrence_id(&created().occurrence_guid),
        crate::record_ids::neutral_component_id(&guid("2ad641b3-9ea3-4e5f-a4da-926c3faeccae")),
        Some(cadmpeg_ir::transform::Transform::identity()),
    );
    occurrence.native_ref = cadmpeg_ir::native::native_record_id(native.to_owned());
    occurrence
}

/// The suppression that `sources` state for the occurrence of the native
/// record `native`, and the losses charged.
fn stated(native: &str, sources: &Sources<'_>) -> (Option<bool>, Vec<LossKind>) {
    let mut occurrences = [occurrence(native)];
    let losses = state(&mut occurrences, sources);
    (
        occurrences[0].suppressed,
        losses.into_iter().map(|loss| loss.code).collect(),
    )
}

/// [`stated`] where each of `scopes` is a timeline item.
fn scoped(
    scopes: &[DesignParameterScope],
    references: &[XrefReference],
    native: &str,
) -> (Option<bool>, Vec<LossKind>) {
    stated(
        native,
        &Sources {
            scopes,
            timelines: &synthetic_feature_timelines(scopes),
            types: &[],
            groups: &[],
            carriers: &[created()],
            references,
        },
    )
}

/// The registration of the item [`GROUP`] under the type `type_guid`.
fn item_type(type_guid: &str) -> SegmentType {
    SegmentType::try_new(
        "f3d:Design/MetaStream.dat:design-type#0".to_owned(),
        SegmentTypeData {
            byte_offset: 0,
            type_guid: guid(type_guid),
            type_guid_offset: 0,
            base_type_guid: BaseTypeGuid::Absent,
            version: 1,
            version_offset: 0,
            module: "Fusion".into(),
            entities: ReferenceRun::unlocated(vec![u64::from(GROUP)]),
        },
    )
    .unwrap()
}

fn assumed() -> Vec<LossKind> {
    vec![F3dLossCode::FeatureOccurrenceSuppressionAssumed.kind()]
}

fn derived_scope(record: u32, suppressed: bool) -> DesignParameterScope {
    let mut scope = DesignParameterScope::try_empty(
        &format!("{STREAM}:design-parameter-scope#{record}"),
        DesignFeatureKind::DerivedInstance,
        record,
    )
    .unwrap();
    if let DesignScopePayloadMut::DerivedInstance(slot) = scope.payload_mut() {
        *slot = Some(derived_construction(
            &created(),
            record + 1,
            record,
            identity_matrix(),
        ));
    }
    scope.tail_flags = Some(flags(suppressed, false));
    scope
}

#[test]
fn a_new_component_step_suppresses_its_occurrence_and_a_rolled_back_step_does_not() {
    let types = [item_type(GROUP_TYPE)];
    let group = DesignNewComponent {
        id: format!("{STREAM}:design-new-component#7"),
        byte_offset: 7,
        record_index: GROUP,
        rows: Vec::new(),
        step_record_index: 501,
        step_byte_offset: 8,
        occurrence_record_index: 345,
        no_result: false,
        rolled_back: false,
    }
    .admit()
    .unwrap();
    for (suppressed, rolled_back, expected) in [
        (false, false, None),
        (true, false, Some(true)),
        (false, true, None),
        (true, true, Some(true)),
    ] {
        let read = stated(
            &created().id,
            &Sources {
                scopes: &[],
                timelines: &[timeline(&[(GROUP, flags(suppressed, rolled_back))])],
                types: &types,
                groups: std::slice::from_ref(&group),
                carriers: &[created()],
                references: &[],
            },
        );
        assert_eq!(read, (expected, Vec::new()), "{suppressed} {rolled_back}");
    }
}

#[test]
fn an_active_creating_scope_keeps_the_occurrence_in_the_product() {
    let native = created().id;
    for (scopes, expected) in [
        (vec![derived_scope(600, true)], Some(true)),
        (vec![derived_scope(600, false)], None),
        (
            vec![derived_scope(600, true), derived_scope(610, false)],
            None,
        ),
    ] {
        assert_eq!(scoped(&scopes, &[], &native), (expected, Vec::new()));
    }
}

#[test]
fn a_suppressed_component_insert_is_an_assumed_suppression() {
    let reference = resolved_role_reference();
    let mut scope = component_insert_scope(50, "resolved-role");
    scope.tail_flags = Some(flags(true, false));
    assert_eq!(
        scoped(&[scope], std::slice::from_ref(&reference), &reference.id),
        (
            Some(true),
            vec![F3dLossCode::FeatureOccurrenceSuppressionAssumed.kind()]
        )
    );
}

#[test]
fn a_suppressed_component_insert_that_two_references_match_takes_both_out() {
    let first = resolved_role_reference();
    let mut second = first.clone();
    second.id = "f3d:xref:reference#0-occurrence-1".into();
    let references = [first, second];
    let mut scope = component_insert_scope(50, "resolved-role");
    scope.tail_flags = Some(flags(true, false));
    for reference in &references {
        assert_eq!(
            scoped(std::slice::from_ref(&scope), &references, &reference.id),
            (
                Some(true),
                vec![F3dLossCode::FeatureOccurrenceSuppressionAssumed.kind()]
            )
        );
    }
}

#[test]
fn a_body_to_component_item_out_of_the_design_keeps_its_occurrence_with_a_loss() {
    let types = [item_type("56225BC7-69B7-446A-9AEA-6AA25BC7806E")];
    for (suppressed, rolled_back) in [(false, false), (true, false), (false, true)] {
        let (state, losses) = stated(
            &created().id,
            &Sources {
                scopes: &[],
                timelines: &[timeline(&[(GROUP, flags(suppressed, rolled_back))])],
                types: &types,
                groups: &[],
                carriers: &[created()],
                references: &[],
            },
        );
        assert_eq!(state, None);
        let assumed = F3dLossCode::FeatureOccurrenceSuppressionAssumed.kind();
        assert_eq!(losses.len(), usize::from(suppressed || rolled_back));
        assert!(losses.iter().all(|loss| *loss == assumed));
    }
}

/// The native record of a container reference to the carrier `created`.
fn external() -> XrefReference {
    let mut reference = resolved_role_reference();
    reference
        .placement_source
        .as_mut()
        .unwrap()
        .carrier_record_index = 345;
    reference
}

fn suppressed_scope(kind: DesignFeatureKind, record: u32) -> DesignParameterScope {
    let mut scope = DesignParameterScope::try_empty(
        &format!("{STREAM}:design-parameter-scope#{record}"),
        kind,
        record,
    )
    .unwrap();
    scope.tail_flags = Some(flags(true, false));
    scope
}

#[test]
fn a_suppressed_paste_takes_a_local_and_an_external_copy_out() {
    let mut scope = suppressed_scope(DesignFeatureKind::CopyPaste, 600);
    if let DesignScopePayloadMut::CopyPaste(slot) = scope.payload_mut() {
        *slot = Some(DesignCopyPasteComponentOperation {
            relation_record_index: 20,
            source_occurrence_record_index: 100,
            copied_occurrence_record_index: 345,
            component_guid: guid("2ad641b3-9ea3-4e5f-a4da-926c3faeccae"),
            source_occurrence_guid: guid("00000000-0000-4000-8000-000000000100").into(),
            copied_occurrence_guid: guid(CREATED).into(),
            source_transform: identity_matrix().try_into().unwrap(),
            source_transform_offset: Some(0),
            copied_transform: identity_matrix().try_into().unwrap(),
            copied_transform_offset: Some(0),
        });
    }
    let reference = external();
    for native in [&created().id, &reference.id] {
        for (tail, expected) in [
            (flags(true, false), Some(true)),
            (flags(false, true), None),
            (flags(false, false), None),
        ] {
            scope.tail_flags = Some(tail);
            assert_eq!(
                scoped(
                    std::slice::from_ref(&scope),
                    std::slice::from_ref(&reference),
                    native
                ),
                (expected, Vec::new())
            );
        }
    }
}

#[test]
fn a_paste_intent_names_the_copy() {
    let mut scope = suppressed_scope(DesignFeatureKind::CopyPaste, 600);
    assert_eq!(
        scoped(std::slice::from_ref(&scope), &[], &created().id),
        (None, assumed()),
        "a paste that names no copy"
    );
    scope.occurrence_transfer_intent = Some(DesignOccurrenceTransferIntent {
        mode: DesignOccurrenceTransferMode::Copy,
        relation_record_index: Some(600),
        occurrence_record_index: Some(345),
        component_record_index: None,
        source_owner_component_record_index: None,
        target_owner_collection_record_index: None,
        target_owner_component_record_index: None,
        source_transform: None,
        target_transform: None,
    });
    assert_eq!(
        scoped(&[scope], &[], &created().id),
        (Some(true), Vec::new())
    );
}

#[test]
fn an_insert_without_a_reference_takes_its_own_occurrence_out() {
    let mut scope = component_insert_scope(50, "no-role");
    scope.tail_flags = Some(flags(true, false));
    let mut own = occurrence(&scope.id);
    own.id = crate::record_ids::neutral_component_insert_occurrence_id(&scope);
    let mut occurrences = [own, occurrence(&created().id)];
    let scopes = [scope];
    let losses = state(
        &mut occurrences,
        &Sources {
            scopes: &scopes,
            timelines: &synthetic_feature_timelines(&scopes),
            types: &[],
            groups: &[],
            carriers: &[created()],
            references: &[],
        },
    );
    assert_eq!(
        occurrences.map(|occurrence| occurrence.suppressed),
        [Some(true), None]
    );
    assert_eq!(
        losses.into_iter().map(|loss| loss.code).collect::<Vec<_>>(),
        assumed()
    );
}

/// An insert whose own placement is read. Its relation names the carrier
/// `carrier`, or is not read.
fn unbound_insert(carrier: Option<u32>, tail: DesignScopeTailFlags) -> DesignParameterScope {
    let mut scope = suppressed_scope(DesignFeatureKind::ComponentInsert, 50);
    scope.tail_flags = Some(tail);
    if let DesignScopePayloadMut::ComponentInsert(slot) = scope.payload_mut() {
        slot.unresolved_placement = Some(DesignComponentInsertPlacement {
            occurrence_identity: 17,
            matrix: None,
            carrier_record_index: carrier,
            occurrence_key: None,
        });
    }
    scope
}

/// The suppression of the occurrence of each of `references` and of the
/// occurrences that the insert `scope` projects at its own placement, and the
/// losses charged.
fn inserted(
    scope: DesignParameterScope,
    references: &[XrefReference],
) -> (Vec<Option<bool>>, Vec<LossKind>) {
    let scopes = [scope];
    let timelines = synthetic_feature_timelines(&scopes);
    let mut occurrences = references
        .iter()
        .map(|reference| occurrence(&reference.id))
        .collect::<Vec<_>>();
    occurrences.extend(
        ComponentInserts::decide(
            &scopes,
            crate::design::test_support::order_of(&timelines),
            references,
        )
        .unresolved_occurrences()
        .unwrap()
        .1,
    );
    let losses = state(
        &mut occurrences,
        &Sources {
            scopes: &scopes,
            timelines: &timelines,
            types: &[],
            groups: &[],
            carriers: &[],
            references,
        },
    );
    (
        occurrences
            .iter()
            .map(|occurrence| occurrence.suppressed)
            .collect(),
        losses.into_iter().map(|loss| loss.code).collect(),
    )
}

#[test]
fn an_insert_whose_relation_is_not_read_charges_the_occurrence_of_the_container() {
    let references = [resolved_role_reference()];
    let assumed = F3dLossCode::FeatureOccurrenceSuppressionAssumed.kind();
    for (tail, own, charges) in [
        (flags(true, false), Some(true), 2),
        (flags(false, true), None, 1),
        (flags(false, false), None, 0),
    ] {
        assert_eq!(
            inserted(unbound_insert(None, tail), &references),
            (vec![None, own], vec![assumed.clone(); charges])
        );
    }
}

#[test]
fn an_insert_whose_relation_is_read_takes_the_occurrences_of_its_carrier_out() {
    let reference = resolved_role_reference();
    let mut second = reference.clone();
    second.id = "f3d:xref:reference#1-occurrence-0".into();
    second.ordinal = 1;
    let one = [reference.clone()];
    let two = [reference, second];
    // One reference is the occurrence of the insert. Two references of the
    // carrier select none, and the insert has none at its own placement.
    for (references, stated) in [(&one[..], 1), (&two[..], 2)] {
        for (tail, suppressed, losses) in [
            (flags(true, false), Some(true), assumed()),
            (flags(false, true), None, Vec::new()),
        ] {
            assert_eq!(
                inserted(unbound_insert(Some(52), tail), references),
                (vec![suppressed; stated], losses)
            );
        }
    }
}

/// A reference that no carrier is bound to can be the one of an insert whose
/// carrier names no occurrence.
#[test]
fn an_insert_beside_an_unbound_reference_charges_the_occurrence_of_the_container() {
    let mut reference = resolved_role_reference();
    reference.placement_source = None;
    let references = [reference];
    for (tail, own, charges) in [
        (flags(true, false), Some(true), 2),
        (flags(false, true), None, 1),
    ] {
        assert_eq!(
            inserted(unbound_insert(Some(52), tail), &references),
            (vec![None, own], vec![assumed()[0].clone(); charges])
        );
    }
    // The role of the construction tells the reference of another insert.
    for (role, charges) in [("resolved-role", 2), ("other-role", 1)] {
        let mut scope = component_insert_scope(50, role);
        scope.tail_flags = Some(flags(true, false));
        assert_eq!(
            inserted(scope, &references),
            (vec![None, Some(true)], vec![assumed()[0].clone(); charges])
        );
    }
}

/// A pattern scope with one generated instance, which the run `instances`
/// states.
fn pattern(instances: Option<DesignRectangularPatternInstances>) -> DesignParameterScope {
    let construction =
        DesignRectangularPatternConstruction::try_from(DesignRectangularPatternConstructionWire {
            u_count: 2,
            v_count: 1,
            u_extent: 1.0,
            v_extent: 0.0,
            owner_record_indices: [1, 2, 3, 4],
            value_offsets: [10, 20, 30, 40],
            instances,
            instance_search_cap: None,
            directions: Vec::new(),
            secondary_direction: None,
            distribution: None,
        })
        .unwrap();
    let mut scope = suppressed_scope(DesignFeatureKind::RectangularPattern, 600);
    if let DesignScopePayloadMut::RectangularPattern(slot) = scope.payload_mut() {
        *slot = Some(construction);
    }
    scope
}

#[test]
fn a_rectangular_pattern_takes_its_generated_occurrence_out() {
    let run = |components: bool| {
        let mut wire = cadmpeg_core::json!({
            "record_indices": [41, 42],
            "transforms": [identity_matrix(), identity_matrix()],
            "transform_offsets": [0, 128]
        });
        if components {
            wire["component_occurrences"] = cadmpeg_core::json!({
                "component_guid": "2ad641b3-9ea3-4e5f-a4da-926c3faeccae",
                "seed_occurrence_guid": "00000000-0000-4000-8000-000000000100",
                "generated_occurrence_guids": [CREATED]
            });
        }
        json::from_value::<DesignRectangularPatternInstances>(wire).unwrap()
    };
    for (instances, expected) in [
        (Some(run(true)), (Some(true), assumed())),
        (Some(run(false)), (None, Vec::new())),
        (None, (None, assumed())),
    ] {
        assert_eq!(scoped(&[pattern(instances)], &[], &created().id), expected);
    }
}

/// The instances of a circular pattern are not read, and a pattern of bodies
/// repeats no occurrence.
#[test]
fn a_circular_pattern_charges_a_repeated_occurrence_that_no_item_creates() {
    let circular = suppressed_scope(DesignFeatureKind::CPattern, 600);
    let native = created().id;
    assert_eq!(
        scoped(std::slice::from_ref(&circular), &[], &native),
        (None, assumed())
    );
    assert_eq!(
        scoped(&[circular.clone(), derived_scope(610, false)], &[], &native),
        (None, Vec::new())
    );
    let mut active = circular;
    active.tail_flags = Some(flags(false, false));
    assert_eq!(scoped(&[active], &[], &native), (None, Vec::new()));
}

/// The tail of the timeline item decides where the scope stores none, as for
/// the feature of the item.
#[test]
fn an_item_tail_decides_for_a_scope_without_one() {
    let mut scope = derived_scope(600, false);
    scope.tail_flags = None;
    let scopes = [scope];
    for (suppressed, expected) in [(true, Some(true)), (false, None)] {
        let read = stated(
            &created().id,
            &Sources {
                scopes: &scopes,
                timelines: &[timeline(&[(600, flags(suppressed, false))])],
                types: &[],
                groups: &[],
                carriers: &[created()],
                references: &[],
            },
        );
        assert_eq!(read, (expected, Vec::new()));
    }
}

#[test]
fn a_scope_off_the_timeline_neither_suppresses_nor_keeps_an_occurrence() {
    for (listed, unlisted, expected) in [(true, false, Some(true)), (false, true, None)] {
        let scopes = [derived_scope(600, listed), derived_scope(610, unlisted)];
        let read = stated(
            &created().id,
            &Sources {
                scopes: &scopes,
                timelines: &synthetic_feature_timelines(&scopes[..1]),
                types: &[],
                groups: &[],
                carriers: &[created()],
                references: &[],
            },
        );
        assert_eq!(read, (expected, Vec::new()));
    }
}

#[test]
fn a_new_component_item_whose_group_is_not_read_charges_a_loss() {
    let types = [item_type(GROUP_TYPE)];
    for (suppressed, expected) in [(true, assumed()), (false, Vec::new())] {
        let read = stated(
            &created().id,
            &Sources {
                scopes: &[],
                timelines: &[timeline(&[(GROUP, flags(suppressed, false))])],
                types: &types,
                groups: &[],
                carriers: &[created()],
                references: &[],
            },
        );
        assert_eq!(read, (None, expected));
    }
}
