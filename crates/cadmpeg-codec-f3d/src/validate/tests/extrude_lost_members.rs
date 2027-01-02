// SPDX-License-Identifier: Apache-2.0
//! The regions of the lost members of a profile group.

use cadmpeg_core::serde_erase::json;

use crate::test_support::extrusion::group;
use crate::validate::parameter_scopes::extrude_lost_members_hold;
use cadmpeg_f3d_native::records::feature::extrude::cap_profile::DesignExtrudeLostMembers;
use cadmpeg_f3d_native::records::feature::scope::{
    DesignExtrudeScope, DesignFeatureKind, DesignParameterScope, DesignScopePayloadMut,
};
use cadmpeg_f3d_native::records::topology::construction::DesignConstructionOperandRole;

fn lost() -> DesignExtrudeLostMembers {
    json::from_value(cadmpeg_core::json!({
        "shown": {
            "origin": {"x": 0.0, "y": 0.0, "z": 4.0},
            "normal": {"x": 0.0, "y": 0.0, "z": 1.0},
            "u_axis": {"x": 1.0, "y": 0.0, "z": 0.0},
            "regions": [{"outer": [{"curve": {
                "kind": "circle", "value": {"center": {"u": 6.0, "v": 1.0}, "radius": 2.0}
            }}]}]
        },
        "record_indices": [112]
    }))
    .unwrap()
}

fn holds(lost: DesignExtrudeLostMembers, members: &[u32]) -> bool {
    let mut scope =
        DesignParameterScope::try_empty("f3d:test:scope#42", DesignFeatureKind::Extrude, 42)
            .unwrap();
    let DesignScopePayloadMut::Extrude(payload) = scope.payload_mut() else {
        panic!("an Extrude scope");
    };
    *payload = Some(DesignExtrudeScope {
        extrude_lost_members: Some(Box::new(lost)),
        ..DesignExtrudeScope::default()
    });
    let role = DesignConstructionOperandRole::ExtrudeProfile;
    let group = group(42, 110, members, role);
    extrude_lost_members_hold(&scope, &std::iter::once(&group))
}

#[test]
fn a_lost_member_is_one_of_several_members_and_has_one_region() {
    assert!(holds(lost(), &[111, 112]));
    assert!(!holds(lost(), &[112]));
    assert!(!holds(lost(), &[111, 113]));
    for change in [
        |lost: &mut DesignExtrudeLostMembers| lost.record_indices.push(111),
        |lost: &mut DesignExtrudeLostMembers| lost.shown.regions.clear(),
        |lost: &mut DesignExtrudeLostMembers| lost.shown.u_axis = lost.shown.normal,
    ] {
        let mut changed = lost();
        change(&mut changed);
        assert!(!holds(changed, &[111, 112, 113]));
    }
}
