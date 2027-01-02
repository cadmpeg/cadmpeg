// SPDX-License-Identifier: Apache-2.0
//! The components of the profile group of an Extrude and of the operand groups
//! of the other features that sweep a profile.

use cadmpeg_core::serde_erase::json;

use crate::validate::parameter_scopes::{extrude_profile_places_hold, operand_places_hold};
use cadmpeg_f3d_native::records::feature::extrude::limit_face::DesignOccurrencePlace;
use cadmpeg_f3d_native::records::feature::extrude::profile_places::DesignProfilePlaces;
use cadmpeg_f3d_native::records::feature::scope::{
    DesignExtrudeScope, DesignFeatureKind, DesignParameterScope, DesignScopePayloadMut,
};
use cadmpeg_f3d_native::records::identity::Located;
use cadmpeg_f3d_native::records::sketch_placement::SketchPlacementMatrix;
use cadmpeg_f3d_native::records::topology::construction::DesignConstructionOperandGroup;

/// The profile role `0x0000004100000000`.
const PROFILE: u64 = 0x41 << 32;

fn places(group: u32, source: &[&str]) -> DesignProfilePlaces {
    let place = |keys: &[&str]| DesignOccurrencePlace {
        keys: keys
            .iter()
            .map(|key| (*key).to_owned().try_into().unwrap())
            .collect(),
        placement: SketchPlacementMatrix::IDENTITY,
    };
    DesignProfilePlaces {
        group_record_index: group,
        own: place(&["1"]),
        source: place(source),
    }
}

fn hold(held: Vec<DesignProfilePlaces>, role: u64, locators: u32) -> bool {
    let mut scope =
        DesignParameterScope::try_empty("f3d:test:scope#42", DesignFeatureKind::Extrude, 42)
            .unwrap();
    let DesignScopePayloadMut::Extrude(payload) = scope.payload_mut() else {
        panic!("an Extrude scope");
    };
    *payload = Some(DesignExtrudeScope {
        extrude_profile_places: held,
        ..DesignExtrudeScope::default()
    });
    let group = group(role, locators);
    extrude_profile_places_hold(&scope, &std::iter::once(&group))
}

fn group(role: u64, locators: u32) -> DesignConstructionOperandGroup {
    let mut wire =
        crate::test_support::history::operand_group_wire("f3d:test:group#43", 42, &[110]);
    wire["role"] = role.into();
    let mut group: DesignConstructionOperandGroup = json::from_value(wire).unwrap();
    group.frame.auxiliary_records = (0..locators)
        .map(|value| Located { value, offset: 0 })
        .collect();
    group
}

#[test]
fn profile_components_name_a_profile_group_and_two_occurrence_paths() {
    assert!(hold(vec![places(43, &[])], PROFILE, 2));
    assert!(!hold(vec![places(43, &[])], PROFILE, 1));
    assert!(!hold(vec![places(43, &[])], 0x8 << 32, 2));
    assert!(!hold(vec![places(44, &[])], PROFILE, 2));
    assert!(!hold(vec![places(43, &["1"])], PROFILE, 2));
    assert!(!hold(vec![places(43, &[]), places(43, &[])], PROFILE, 2));
}

#[test]
fn operand_components_stand_on_a_scope_that_sweeps_a_profile() {
    let hold = |kind: DesignFeatureKind, role: u64| {
        let mut scope = DesignParameterScope::try_empty("f3d:test:scope#42", kind, 42).unwrap();
        scope.operand_places = vec![places(43, &[])];
        operand_places_hold(&scope, &std::iter::once(&group(role, 2)))
    };
    assert!(hold(DesignFeatureKind::Revolve, 0x21 << 32));
    assert!(hold(DesignFeatureKind::Loft, PROFILE));
    assert!(hold(DesignFeatureKind::Split, 0x21 << 32));
    assert!(!hold(DesignFeatureKind::Split, 0x4 << 32));
    assert!(!hold(DesignFeatureKind::Revolve, 0x8 << 32));
    assert!(!hold(DesignFeatureKind::Extrude, PROFILE));
}
