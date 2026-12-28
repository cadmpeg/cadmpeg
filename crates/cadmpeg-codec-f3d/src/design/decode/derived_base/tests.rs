// SPDX-License-Identifier: Apache-2.0

use super::{
    companion, mirror, mirror_owner, owner, DesignPrimaryFrame, View, PRESENTATION, TYPE_GUID,
};
use cadmpeg_f3d_native::records::entity_header::{
    BaseTypeGuid, SegmentTypeData, DESIGN_MODULE_FUSION,
};
use cadmpeg_f3d_native::records::feature::component_item::DesignComponentItem;
use cadmpeg_f3d_native::records::feature::derived_base::{
    DesignDerivedBaseOwner, DesignDerivedBaseRun,
};
use cadmpeg_f3d_native::records::feature::scope::{DesignFeatureKind, DesignParameterScope};
use cadmpeg_f3d_native::records::identity::{Located, ReferenceRun};
use cadmpeg_f3d_native::records::references::DesignClassTag;
use std::collections::HashSet;

fn source_frame() -> Vec<u8> {
    let mut bytes = vec![0; 562];
    for at in [19, 24, 39, 54, 59, 74, 85] {
        bytes[at] = 1;
    }
    bytes[20..24].copy_from_slice(&2u32.to_le_bytes());
    bytes[70..74].copy_from_slice(&1u32.to_le_bytes());
    for (at, value) in [(25, 31u64), (40, 41), (60, 51), (75, 61), (86, 41)] {
        bytes[at..at + 8].copy_from_slice(&value.to_le_bytes());
    }
    bytes
}

#[test]
fn source_pair_preserves_wide_body_references_and_checks_location_arithmetic() {
    let mut bytes = source_frame();
    bytes[75..83].copy_from_slice(&u64::MAX.to_le_bytes());
    assert_eq!(
        super::derived_base_source(&bytes, 0)
            .unwrap()
            .source_body
            .value,
        u64::MAX
    );
    assert!(super::derived_base_source(&bytes, usize::MAX).is_none());
    let mut source = super::derived_base_source(&bytes, 1000).unwrap();
    source.source_body.offset += 1;
    assert!(!source.frame_holds(1000, 1444));
}

fn mixed_frame(bodies: &[(u64, bool)], typed_owner: bool) -> Vec<u8> {
    let mut bytes = vec![0; 19];
    bytes.push(1);
    let count = u32::try_from(bodies.len()).unwrap();
    bytes.extend_from_slice(&count.to_le_bytes());
    let reference = |bytes: &mut Vec<u8>, target: u64, typed: bool| {
        bytes.push(1);
        bytes.extend_from_slice(&target.to_le_bytes());
        if typed {
            bytes.extend_from_slice(&36_u32.to_le_bytes());
            bytes.extend_from_slice(super::MIRROR_COMPONENT.as_bytes());
        }
        bytes.extend_from_slice(&[0; 2]);
    };
    for (body, typed) in bodies {
        reference(&mut bytes, *body, *typed);
        bytes.extend_from_slice(&[0; 4]);
    }
    bytes.extend_from_slice(&[1, 0, 0, 0, 0]);
    reference(&mut bytes, 51, typed_owner);
    bytes
}

#[test]
fn a_body_run_reads_plain_and_typed_references_together() {
    let bodies = [(31, false), (32, true), (41, true), (42, false)];
    let run = super::derived_base_run(&mixed_frame(&bodies, false), 1000).unwrap();
    let located = |value, offset| Located { value, offset };
    assert_eq!(run.results, [located(41, 1095), located(42, 1150)]);
    assert_eq!(run.owner, located(51, 1170));
    let mut moved = run;
    moved.results[0].offset -= 40;
    assert!(!moved.frame_holds(1000, 1171));
}

#[test]
fn mirror_derived_base_owner_requires_registered_reciprocal_references() {
    let mut scope = DesignParameterScope::try_empty(
        "f3d:Design/BulkStream.dat:design-parameter-scope#6",
        DesignFeatureKind::native("Derived Base Feature"),
        6,
    )
    .unwrap();
    scope
        .try_edit(|draft| {
            draft.history_state_id = Some(3);
            draft.previous_history_state_id = Some(2);
            draft.paired_byte_offset = 634;
            draft.frame_length = 634;
            draft.layout_fixture_references();
            draft.layout_fixture_tail();
        })
        .unwrap();

    let type_row = |guid: &str, version| SegmentTypeData {
        byte_offset: 0,
        type_guid: guid.to_owned().try_into().unwrap(),
        type_guid_offset: 0,
        base_type_guid: BaseTypeGuid::Absent,
        version,
        version_offset: 0,
        module: DESIGN_MODULE_FUSION.into(),
        entities: ReferenceRun::unlocated(Vec::new()),
    };
    let scope_type = type_row(TYPE_GUID, 10);
    let companion_type = type_row(PRESENTATION, 1);
    let tag = DesignClassTag::try_from("256".to_owned()).unwrap();
    let frames = [
        DesignPrimaryFrame {
            entity_id: 6,
            class_tag: tag.clone(),
            start: 0,
            member_end: 634,
            end: 664,
            design_type: &scope_type,
        },
        DesignPrimaryFrame {
            entity_id: 7,
            class_tag: tag,
            start: 664,
            member_end: 779,
            end: 779,
            design_type: &companion_type,
        },
    ];
    let mut bytes = [0; 779];
    bytes[20..24].copy_from_slice(&2_u32.to_le_bytes());
    let mut body_rows = Vec::new();
    for target in [9, 10] {
        crate::test_support::push_marked_reference(&mut body_rows, target);
        body_rows.extend_from_slice(&[0; 4]);
    }
    bytes[24..54].copy_from_slice(&body_rows);
    let reference = |bytes: &mut [u8], at: usize, index: u64| {
        bytes[at] = 1;
        bytes[at + 1..at + 9].copy_from_slice(&index.to_le_bytes());
    };
    for (at, index) in [
        (owner::MARKER, 4),
        (mirror::COMPANION_REFERENCE, 7),
        (664 + companion::OWNER_REFERENCE, 4),
        (664 + companion::SCOPE_REFERENCE, 6),
        (664 + companion::REPEATED_SCOPE_REFERENCE, 6),
    ] {
        reference(&mut bytes, at, index);
    }
    let owners = HashSet::from([4]);
    let read = |bytes: &[u8], frames: &[DesignPrimaryFrame<'_>], owners: &HashSet<u64>| {
        mirror_owner(View::over_retained(bytes), &scope, frames, owners)
    };
    let binding = read(&bytes, &frames, &owners).unwrap();
    assert_eq!(binding.record_index.value, 4);
    assert_eq!(binding.record_index.offset, 60);
    assert_eq!(binding.repeat_offset, 695);
    let result = binding.result_body.unwrap();
    assert_eq!(result.value, 10);
    assert_eq!(result.offset, 40);
    let mut bound_scope = scope.clone();
    bound_scope.derived_base_owner = Some(binding);
    let wire = cadmpeg_f3d_native::native::parameter_scope_to_json_value(&bound_scope).unwrap();
    let decoded: DesignParameterScope =
        cadmpeg_f3d_native::native::parameter_scope_from_json_value(wire).unwrap();
    assert_eq!(decoded.derived_base_owner, Some(binding));
    let mut missing_result = bytes;
    missing_result[39] = 0;
    let owner_only = read(&missing_result, &frames, &owners).unwrap();
    assert_eq!(owner_only.record_index, binding.record_index);
    assert_eq!(owner_only.result_body, None);

    let mut wrong_type = frames.clone();
    wrong_type[1].design_type = &scope_type;
    assert!(read(&bytes, &wrong_type, &owners).is_none());
    assert!(read(&bytes, &frames, &HashSet::new()).is_none());
    assert!(read(&bytes[..778], &frames, &owners).is_none());
    for at in [
        owner::MARKER + 9,
        mirror::COMPANION_REFERENCE + 1,
        mirror::CLOSING_ZEROES,
        664 + companion::OWNER_REFERENCE + 1,
        664 + companion::SCOPE_REFERENCE + 1,
        664 + companion::REPEATED_SCOPE_REFERENCE + 1,
    ] {
        let mut malformed = bytes;
        malformed[at] ^= 1;
        assert!(read(&malformed, &frames, &owners).is_none(), "{at}");
    }
}

#[test]
fn a_body_run_names_a_derive_record_as_the_owner_of_its_scope() {
    let owners = |derives: &[u64], mirrors: &[u64], scopes: &[u64]| super::RunOwners {
        mirrors: mirrors.iter().copied().collect(),
        derives: derives.iter().copied().collect(),
        scopes: scopes.iter().map(|scope| (*scope, 8)).collect(),
    };
    let read = |bodies: &[(u64, bool)], typed, owners: &super::RunOwners, repeated| {
        let mut scope = DesignParameterScope::try_empty(
            "f3d:Design/BulkStream.dat:design-parameter-scope#6",
            DesignFeatureKind::native("Derived Base Feature"),
            6,
        )
        .unwrap();
        scope.derived_base_owner = repeated;
        let derive = super::mark_run(&mut scope, &mixed_frame(bodies, typed), 0, owners);
        assert_eq!(scope.component_unread, owners.mirrors.contains(&41));
        let run = scope.derived_base_run;
        assert_eq!(
            run.as_ref().is_some_and(|run| run.owner_assumed),
            derive.is_some()
        );
        (
            derive,
            run.map(|run| run.results.iter().map(|body| body.value).collect()),
        )
    };
    let derive = owners(&[51], &[], &[6]);
    let two = [(31, false), (41, false)];
    let four = [(31, true), (32, true), (41, true), (42, true)];
    assert_eq!(read(&two, false, &derive, None), (Some(8), Some(vec![41])));
    assert_eq!(
        read(&four, true, &derive, None),
        (Some(8), Some(vec![41, 42]))
    );
    let both = owners(&[51], &[41], &[6]);
    assert_eq!(read(&two, false, &both, None), (Some(8), Some(vec![41])));
    let odd = [(31, false), (32, false), (41, false)];
    assert_eq!(read(&odd, false, &derive, None), (None, None));
    assert_eq!(read(&[], false, &derive, None), (None, None));
    let unversioned = owners(&[51], &[], &[]);
    assert_eq!(read(&two, false, &unversioned, None), (None, None));
    let other = owners(&[52], &[], &[6]);
    assert_eq!(read(&two, false, &other, None), (None, None));
    let mirror = owners(&[], &[51], &[]);
    assert_eq!(read(&two, false, &mirror, None), (None, Some(vec![41])));
    let repeated = DesignDerivedBaseOwner {
        record_index: Located {
            value: 51,
            offset: 60,
        },
        repeat_offset: 100,
        result_body: None,
    };
    assert_eq!(read(&two, false, &derive, Some(repeated)), (None, None));
}

#[test]
fn an_assumed_owner_is_accepted_only_for_a_scope_that_nothing_else_claims() {
    const STREAM: &str = "f3d:Design/BulkStream.dat";
    let located = |value| Located { value, offset: 0 };
    let scope = |record: u32, owner_assumed: Option<bool>| {
        let mut scope = DesignParameterScope::try_empty(
            &format!("{STREAM}:design-parameter-scope#{record}"),
            DesignFeatureKind::native("Derived Base Feature"),
            record,
        )
        .unwrap();
        scope.derived_base_run = owner_assumed.map(|owner_assumed| DesignDerivedBaseRun {
            owner: located(51),
            results: vec![located(41)],
            owner_assumed,
        });
        scope
    };
    let mut created = scope(7, Some(true));
    created.component_item = Some(DesignComponentItem {
        item: located(52),
        collection: located(40),
    });
    let mut unread = scope(8, Some(true));
    unread.component_unread = true;
    let mut linking = scope(10, None);
    linking.linked_scopes = vec![9];
    let mut scopes = [
        scope(5, Some(true)),
        scope(6, Some(true)),
        created,
        unread,
        scope(9, Some(true)),
        linking,
        scope(11, Some(true)),
        scope(12, Some(false)),
    ];
    let timeline =
        crate::design::test_support::timeline_with(STREAM, 0, 1, 0, 1, &[10, 11, 12, 51]);
    let versions = [5, 6, 7, 8, 9, 11].map(|record| ((STREAM.to_owned(), record), 8));
    let losses = super::settle_assumed_runs(
        &mut scopes,
        &[timeline],
        &super::AssumedRuns::from(versions),
    );
    let kept = scopes
        .iter()
        .filter(|scope| scope.derived_base_run.is_some())
        .map(|scope| scope.record_index)
        .collect::<Vec<_>>();
    assert_eq!(kept, [5, 6, 12]);
    let [loss] = losses.as_slice() else {
        panic!("one loss for the two scopes of one record: {losses:?}");
    };
    assert_eq!(
        loss.code,
        crate::loss::F3dLossCode::FeatureDerivedBaseOwnerAssumed.kind()
    );
    assert!(loss.message.contains("scopes 5, 6 of type version 8"));
}
