// SPDX-License-Identifier: Apache-2.0

use crate::design::decode::operands::face_sources::indexed_operand_headers;
use crate::design::decode::operands::sketch_profiles::bind_sketch_profiles;
use crate::test_support::multiple_profiles::fixture;
use cadmpeg_core::serde_erase::json;
use cadmpeg_f3d_native::records::decal::DesignRecordHeader;
use cadmpeg_f3d_native::records::entity_header::DesignEntityHeader;
use cadmpeg_f3d_native::records::feature::scope::DesignParameterScope;
use cadmpeg_ir::report::loss::LossNote;

#[track_caller]
fn bound_losses(
    archive: &[u8],
    scope: &mut DesignParameterScope,
    headers: &[DesignRecordHeader],
    entities: &[DesignEntityHeader],
) -> Vec<LossNote> {
    crate::test_support::zip_fixture::with_scan(archive, |scan| {
        bind_sketch_profiles(
            scan,
            std::slice::from_mut(scope),
            &indexed_operand_headers(headers),
            entities,
            &mut Vec::new(),
        )
        .unwrap()
    })
}

#[test]
fn multiple_sketch_profiles_remain_native_with_one_loss() {
    let (archive, mut scope, headers, entities) = fixture(2);
    let losses = bound_losses(&archive, &mut scope, &headers, &entities);
    assert_eq!(losses.len(), 1);
    assert_eq!(
        losses[0].code.local_code(),
        "feature.extrude-profile-group-native"
    );
    assert!(scope.extrude_profile().is_none());
    let profiles = scope.extrude_native_profiles().unwrap();
    assert_eq!(
        profiles
            .iter()
            .map(|profile| profile.record_index)
            .collect::<Vec<_>>(),
        [100, 200]
    );
    assert_eq!(
        profiles
            .iter()
            .map(|profile| profile.entity_id.as_str())
            .collect::<Vec<_>>(),
        ["0_172", "0_173"]
    );
}

#[test]
fn compact_profile_flags_are_retained_and_report_the_assumption() {
    for (bytes, flags) in [
        ([1, 0], [true, false]),
        ([0, 1], [false, true]),
        ([1, 1], [true, true]),
    ] {
        for tail_length in [82, 89, 93] {
            let (archive, mut scope, headers, entities) =
                crate::test_support::multiple_profiles::fixture_with_flags(
                    1,
                    Some((bytes, tail_length)),
                );
            let losses = bound_losses(&archive, &mut scope, &headers, &entities);
            assert_eq!(losses.len(), 1);
            assert_eq!(
                losses[0].code.local_code(),
                "feature.sketch-profile-flags-assumed"
            );
            assert_eq!(
                losses[0].message,
                format!(
                    "Sketch-profile operand record 100 has compact tail flags [{}, {}]; the flags are assumed not to change the profile interpretation.",
                    bytes[0], bytes[1]
                )
            );
            let profile = scope.extrude_profile().unwrap();
            assert_eq!(profile.entity_id.as_str(), "0_172");
            assert_eq!(profile.compact_tail_flags, Some(flags));
            let native = json::to_value(profile).unwrap();
            assert_eq!(native["compact_tail_flags"], cadmpeg_core::json!(flags));
            let decoded: cadmpeg_f3d_native::records::topology::sketch_profile::DesignSketchProfileOperand =
                json::from_value(native).unwrap();
            assert_eq!(decoded.compact_tail_flags, Some(flags));
        }
    }
}

#[test]
fn profile_of_an_unregistered_sketch_remains_native_with_one_loss() {
    let (archive, mut scope, headers, mut entities) = fixture(2);
    entities.retain(|entity| entity.entity_id.as_str() != "0_173");
    let losses = bound_losses(&archive, &mut scope, &headers, &entities);
    assert_eq!(losses.len(), 1);
    assert_eq!(
        losses[0].code.local_code(),
        "feature.extrude-profile-sketch-absent"
    );
    assert!(losses[0]
        .message
        .contains(crate::record_ids::neutral_feature_id(&scope).as_str()));
    assert!(scope.extrude_profile().is_none());
    let profiles = scope.extrude_native_profiles().unwrap();
    assert_eq!(
        profiles
            .iter()
            .map(|profile| (profile.entity_id.as_str(), profile.sketch_absent))
            .collect::<Vec<_>>(),
        [("0_172", false), ("0_173", true)]
    );
}

#[test]
fn members_of_kind_zero_report_the_assumed_kind_where_the_operand_is_read() {
    use crate::test_support::multiple_profiles::{
        fixture_with_nested_records, kind_zero_selection,
    };

    for (count, member_len, code) in [
        (1, 40, "feature.profile-entry-kind-assumed"),
        (1, 32, "feature.profile-entry-kind-assumed"),
        (2, 40, "feature.extrude-profile-sketch-absent"),
        (2, 32, "feature.extrude-profile-sketch-absent"),
    ] {
        let (archive, mut scope, headers, mut entities) =
            fixture_with_nested_records(count, None, &|bytes, record| {
                kind_zero_selection(bytes, record, member_len);
            });
        entities.retain(|entity| entity.entity_id.as_str() != "0_173");
        let losses = bound_losses(&archive, &mut scope, &headers, &entities);
        assert_eq!(
            losses
                .iter()
                .map(|loss| loss.code.local_code())
                .collect::<Vec<_>>(),
            [code]
        );
    }
}

#[test]
fn a_sweep_or_base_flange_reports_the_profiles_that_it_does_not_bind() {
    use cadmpeg_f3d_native::records::feature::scope::DesignFeatureKind;

    for kind in [DesignFeatureKind::Sweep, DesignFeatureKind::BaseFlange] {
        for (registered, expected) in [
            (2, "feature.profile-group-native"),
            (1, "feature.profile-sketch-absent"),
        ] {
            let (archive, extrude, headers, entities) = fixture(2);
            let mut scope =
                DesignParameterScope::try_empty(&extrude.id, kind.clone(), extrude.record_index)
                    .unwrap();
            scope
                .try_edit(|draft| {
                    draft.reference_members = extrude.reference_members().clone();
                    draft.layout_fixture_references();
                    draft.layout_fixture_tail();
                })
                .unwrap();
            let losses = bound_losses(&archive, &mut scope, &headers, &entities[..registered]);
            assert_eq!(
                losses
                    .iter()
                    .map(|loss| loss.code.local_code())
                    .collect::<Vec<_>>(),
                [expected],
                "{kind:?} with {registered} sketches"
            );
        }
    }
}
