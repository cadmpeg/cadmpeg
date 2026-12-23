// SPDX-License-Identifier: Apache-2.0
//! The suppression of the occurrences that a timeline item creates.

use cadmpeg_ir::products::Occurrence;
use cadmpeg_ir::report::loss::LossKind;

use super::{
    carrier, component_insert_scope, derived_construction, guid, identity_matrix, placed,
    resolved_role_reference, DesignComponentOccurrence, DesignParameterScope, DOCUMENT_ROOT,
    STREAM,
};
use crate::design::components::suppressed::{state, Sources};
use crate::loss::F3dLossCode;
use crate::records::entity_header::{
    BaseTypeGuid, DesignFeatureTimeline, DesignTimelineFrame, DesignTimelineItemTail, SegmentType,
    SegmentTypeData,
};
use crate::records::feature::new_component::DesignNewComponent;
use crate::records::feature::scope::{
    DesignFeatureKind, DesignScopePayloadMut, DesignScopeTailFlags,
};
use crate::records::identity::{Located, ReferenceRun};
use crate::records::xref::XrefReference;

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

/// A timeline of the one item `record`, whose record stores `tail`.
fn timeline(record: u32, tail: DesignScopeTailFlags) -> DesignFeatureTimeline {
    let one = std::num::NonZeroU64::new(1).unwrap();
    DesignFeatureTimeline::try_new(
        crate::ids::native_design_feature_timeline_id_in_stream(STREAM, 0),
        DesignTimelineFrame::test_items(
            0,
            vec![Located {
                value: u64::from(record),
                offset: 0,
            }],
        ),
        "256".to_owned().try_into().unwrap(),
        one,
        0,
        one,
    )
    .unwrap()
    .with_item_tails(vec![DesignTimelineItemTail {
        record_index: u64::from(record),
        flags: tail,
    }])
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

fn scoped(
    scopes: &[DesignParameterScope],
    references: &[XrefReference],
    native: &str,
) -> (Option<bool>, Vec<LossKind>) {
    stated(
        native,
        &Sources {
            scopes,
            timelines: &[],
            types: &[],
            groups: &[],
            carriers: &[created()],
            references,
        },
    )
}

fn derived_scope(record: u32, suppressed: bool) -> DesignParameterScope {
    let mut scope = DesignParameterScope::empty(
        &format!("{STREAM}:design-parameter-scope#{record}"),
        DesignFeatureKind::DerivedInstance,
        record,
    );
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
    let group = DesignNewComponent::try_new(
        format!("{STREAM}:design-new-component#7"),
        7,
        GROUP,
        501,
        8,
        345,
    )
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
                timelines: &[timeline(GROUP, flags(suppressed, rolled_back))],
                types: &[],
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
fn a_body_to_component_item_out_of_the_design_keeps_its_occurrence_with_a_loss() {
    let types = [SegmentType::try_new(
        "f3d:Design/MetaStream.dat:design-type#0".to_owned(),
        SegmentTypeData {
            byte_offset: 0,
            type_guid: guid("56225BC7-69B7-446A-9AEA-6AA25BC7806E"),
            type_guid_offset: 0,
            base_type_guid: BaseTypeGuid::Absent,
            version: 1,
            version_offset: 0,
            module: "Fusion".into(),
            entities: ReferenceRun::unlocated(vec![u64::from(GROUP)]),
        },
    )
    .unwrap()];
    for (suppressed, rolled_back) in [(false, false), (true, false), (false, true)] {
        let (state, losses) = stated(
            &created().id,
            &Sources {
                scopes: &[],
                timelines: &[timeline(GROUP, flags(suppressed, rolled_back))],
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
