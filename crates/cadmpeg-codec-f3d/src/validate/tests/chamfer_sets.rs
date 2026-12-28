// SPDX-License-Identifier: Apache-2.0
//! Chamfer set list validation.

use super::findings_of;
use cadmpeg_f3d_native::records::feature::chamfer_set::DesignChamferSetSpec;
use cadmpeg_f3d_native::records::feature::scope::DesignScopePayloadMut;

#[test]
fn a_set_can_name_a_record_that_is_no_decoded_owner() {
    let result = crate::test_support::native_fixture::decode_full(include_bytes!(
        "../../../../../corpus/f3d/chamfer_mixed_sets.f3d"
    ));
    let stored = crate::test_support::native_fixture::f3d_native(result.ir());
    let set_record = stored
        .design_parameter_scopes
        .iter()
        .find_map(|scope| Some(scope.chamfer_sets()?.sets[0].record_index))
        .expect("a chamfer with sets");
    let findings = |edit: &dyn Fn(&mut DesignChamferSetSpec), owned: bool| {
        let mut native = stored.clone();
        if !owned {
            native.design_parameter_owners.clear();
        }
        for scope in &mut native.design_parameter_scopes {
            if let DesignScopePayloadMut::Chamfer(chamfer) = scope.payload_mut() {
                for set in chamfer.sets.iter_mut().flat_map(|list| &mut list.sets) {
                    edit(&mut set.spec);
                }
            }
        }
        findings_of(&native, crate::validate::chamfer_sets::validate)
            .into_iter()
            .filter(|finding| finding.message.contains("Chamfer set names"))
            .count()
    };
    assert!(!stored
        .design_parameter_owners
        .iter()
        .any(|owner| owner.record_index() == set_record));
    let unowned = |spec: &mut DesignChamferSetSpec| {
        *spec = DesignChamferSetSpec::TwoDistances {
            first_owner_record_index: set_record,
            second_owner_record_index: set_record + 1_000_000,
        };
    };
    assert_eq!(findings(&|_| {}, true), 0);
    assert_eq!(findings(&unowned, true), 0);
    assert_eq!(findings(&|_| {}, false), 0);
    let first_owner = stored.design_parameter_owners[0].record_index();
    let same_owner = |spec: &mut DesignChamferSetSpec| {
        *spec = DesignChamferSetSpec::TwoDistances {
            first_owner_record_index: first_owner,
            second_owner_record_index: first_owner,
        };
    };
    assert_eq!(findings(&same_owner, true), 1);
}
