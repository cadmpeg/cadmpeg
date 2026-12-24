// SPDX-License-Identifier: Apache-2.0

use crate::design::decode::operands::sketch_profiles::bind_sketch_profiles;
use crate::records::decal::DesignRecordHeader;
use crate::records::entity_header::DesignEntityHeader;
use crate::records::feature::scope::DesignParameterScope;
use crate::test_support::multiple_profiles::fixture;
use cadmpeg_core::serde_erase::json;
use cadmpeg_ir::report::loss::LossNote;

/// Binds the sketch profiles of `archive` to `scope` and returns the losses.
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
            headers,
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
fn one_sketch_profile_binds_without_a_native_group_loss() {
    let (archive, mut scope, headers, entities) = fixture(1);
    let losses = bound_losses(&archive, &mut scope, &headers, &entities);
    assert!(losses.is_empty());
    assert_eq!(scope.extrude_profile().unwrap().record_index, 100);
    assert!(scope.extrude_native_profiles().is_none());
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
            let decoded: crate::records::topology::sketch_profile::DesignSketchProfileOperand =
                json::from_value(native).unwrap();
            assert_eq!(decoded.compact_tail_flags, Some(flags));
        }
    }
}

#[test]
fn compact_profile_flags_require_binary_values() {
    for tail_length in [82, 89, 93] {
        for flags in [[2, 0], [0, 2]] {
            let (archive, mut scope, headers, entities) =
                crate::test_support::multiple_profiles::fixture_with_flags(
                    1,
                    Some((flags, tail_length)),
                );
            let losses = bound_losses(&archive, &mut scope, &headers, &entities);
            assert!(losses.is_empty());
            assert!(scope.extrude_profile().is_none());
        }
    }
}

#[test]
fn compact_profile_zero_flags_bind_without_an_assumption_loss() {
    for tail_length in [82, 89, 93] {
        let (archive, mut scope, headers, entities) =
            crate::test_support::multiple_profiles::fixture_with_flags(
                1,
                Some(([0, 0], tail_length)),
            );
        let losses = bound_losses(&archive, &mut scope, &headers, &entities);
        assert!(losses.is_empty());
        let profile = scope.extrude_profile().unwrap();
        assert_eq!(profile.entity_id.as_str(), "0_172");
        assert_eq!(profile.compact_tail_flags, Some([false, false]));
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
    use crate::test_support::multiple_profiles::{fixture_with_nested_records, region_selection};

    for (count, code) in [
        (1, "feature.profile-entry-kind-assumed"),
        (2, "feature.extrude-profile-sketch-absent"),
    ] {
        let (archive, mut scope, headers, mut entities) =
            fixture_with_nested_records(count, None, &|bytes, record| {
                region_selection(bytes, record, &[(5, 0, true)], [0, 1, 1]);
                // The member, its exterior byte, the count of the atomic
                // regions and the companion header end the records.
                let kind_at = bytes.len() - 11 - 4 - 1 - 40;
                assert_eq!(bytes[kind_at], 3);
                bytes[kind_at] = 0;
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
fn profile_of_an_unregistered_sketch_needs_a_sketch_prefix_in_the_stream() {
    let (archive, mut scope, headers, _) = fixture(1);
    let losses = bound_losses(&archive, &mut scope, &headers, &[]);
    assert!(losses.is_empty());
    assert!(scope.extrude_profile().is_none());
    assert!(scope.extrude_native_profiles().is_none());
}
