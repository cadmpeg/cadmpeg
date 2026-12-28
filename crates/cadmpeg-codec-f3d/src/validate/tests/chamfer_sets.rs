// SPDX-License-Identifier: Apache-2.0
//! Chamfer set list validation.

use super::findings_of;
use cadmpeg_f3d_native::records::feature::chamfer_set::DesignChamferSetSpec;
use cadmpeg_f3d_native::records::feature::scope::DesignScopePayloadMut;

type Edit<'a> = &'a dyn Fn(DesignChamferSetSpec) -> DesignChamferSetSpec;

/// The owner of a value can be a record that the decoder does not read, alone or
/// beside a decoded one.
#[test]
fn a_set_can_name_a_record_of_its_scope_without_a_decoded_owner() {
    use DesignChamferSetSpec::{DistanceAngle, EqualDistance, TwoDistances};
    let result = crate::test_support::native_fixture::decode_full(include_bytes!(
        "../../../../../corpus/f3d/chamfer_mixed_sets.f3d"
    ));
    let stored = crate::test_support::native_fixture::f3d_native(result.ir());
    let sets = stored
        .design_parameter_scopes
        .iter()
        .find_map(|scope| Some(&scope.chamfer_sets()?.sets))
        .expect("a chamfer with sets");
    let angles = sets
        .iter()
        .filter_map(|set| match set.spec {
            DistanceAngle {
                angle_owner_record_index,
                ..
            } => Some(angle_owner_record_index),
            _ => None,
        })
        .collect::<Vec<_>>();
    assert!(!angles.is_empty());
    let group = sets[0].group_record_index.expect("an edge group");
    let member = stored
        .design_construction_operand_groups
        .iter()
        .find(|stored| stored.record_index == group)
        .expect("the edge group")
        .members()[0]
        .value;
    let findings = |edit: Edit<'_>, is_decoded: &dyn Fn(u32) -> bool| {
        let mut native = stored.clone();
        native
            .design_parameter_owners
            .retain(|owner| is_decoded(owner.record_index()));
        for scope in &mut native.design_parameter_scopes {
            if let DesignScopePayloadMut::Chamfer(chamfer) = scope.payload_mut() {
                for set in chamfer.sets.iter_mut().flat_map(|list| &mut list.sets) {
                    set.spec = edit(set.spec);
                }
            }
        }
        findings_of(&native, crate::validate::chamfer_sets::validate)
            .into_iter()
            .filter(|finding| finding.message.contains("Chamfer set names"))
            .count()
    };
    let equal = |record: u32| {
        move |spec| match spec {
            EqualDistance { .. } => EqualDistance {
                distance_owner_record_index: record,
            },
            other => other,
        }
    };
    let exchanged = |spec| match spec {
        DistanceAngle {
            distance_owner_record_index: distance,
            angle_owner_record_index: angle,
        } => DistanceAngle {
            distance_owner_record_index: angle,
            angle_owner_record_index: distance,
        },
        other => other,
    };
    let as_stored = |spec| spec;
    let same = |spec| match spec {
        TwoDistances {
            first_owner_record_index,
            ..
        } => TwoDistances {
            first_owner_record_index,
            second_owner_record_index: first_owner_record_index,
        },
        other => other,
    };
    assert_eq!(findings(&as_stored, &|_| true), 0);
    assert_eq!(findings(&as_stored, &|_| false), 0);
    assert_eq!(findings(&as_stored, &|record| !angles.contains(&record)), 0);
    let errors: [(&str, Edit<'_>); 6] = [
        ("an edge group", &equal(group)),
        ("a set", &equal(sets[0].record_index)),
        ("a member of an edge group", &equal(member)),
        ("a record outside the scope", &equal(u32::MAX)),
        ("the angle and the distance exchanged", &exchanged),
        ("one owner for two distances", &same),
    ];
    for (case, edit) in errors {
        assert_eq!(findings(edit, &|_| true), 1, "{case}");
    }
}
