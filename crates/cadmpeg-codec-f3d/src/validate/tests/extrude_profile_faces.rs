// SPDX-License-Identifier: Apache-2.0
//! The faces of another component that the profile group of an Extrude selects.

use cadmpeg_core::serde_erase::json;

use crate::validate::parameter_scopes::extrude_profile_faces_hold;
use cadmpeg_f3d_native::records::feature::extrude::limit_face::{
    DesignExtrudeLimitFace, DesignOccurrencePlace,
};
use cadmpeg_f3d_native::records::feature::input_state::DesignInputEntity;
use cadmpeg_f3d_native::records::feature::scope::{
    DesignExtrudeScope, DesignFeatureKind, DesignParameterScope, DesignScopePayloadMut,
};
use cadmpeg_f3d_native::records::identity::Located;
use cadmpeg_f3d_native::records::sketch_placement::SketchPlacementMatrix;
use cadmpeg_f3d_native::records::topology::construction::{
    DesignConstructionOperandGroup, DesignGroupEntity,
};

/// The profile role `0x0000004100000000`.
const PROFILE: u64 = 0x41 << 32;

fn place(key: &str) -> DesignOccurrencePlace {
    DesignOccurrencePlace {
        keys: vec![key.to_owned().try_into().unwrap()],
        placement: SketchPlacementMatrix::IDENTITY,
    }
}

fn face(record_index: u32, slot: i64) -> DesignExtrudeLimitFace {
    DesignExtrudeLimitFace {
        group_record_index: 43,
        record_index,
        own: place("1"),
        target: place("2"),
        brep_source: "a.smbh".into(),
        state_id: 3,
        face: DesignInputEntity {
            entity: DesignGroupEntity::Face,
            slot,
            witness: cadmpeg_ir::design::selection::Witness::default(),
            reversed: false,
            plain_edge: false,
        },
        by_own_name: true,
    }
}

fn hold(faces: Vec<DesignExtrudeLimitFace>, role: u64) -> bool {
    let mut scope =
        DesignParameterScope::try_empty("f3d:test:scope#42", DesignFeatureKind::Extrude, 42)
            .unwrap();
    let DesignScopePayloadMut::Extrude(payload) = scope.payload_mut() else {
        panic!("an Extrude scope");
    };
    *payload = Some(DesignExtrudeScope {
        extrude_profile_faces: faces,
        ..DesignExtrudeScope::default()
    });
    let mut wire =
        crate::test_support::history::operand_group_wire("f3d:test:group#43", 42, &[110, 120]);
    wire["role"] = role.into();
    let mut group: DesignConstructionOperandGroup = json::from_value(wire).unwrap();
    group.frame.auxiliary_records = [100, 103]
        .map(|value| Located { value, offset: 0 })
        .to_vec();
    extrude_profile_faces_hold(&scope, &std::iter::once(&group))
}

#[test]
fn profile_faces_are_one_for_each_member_in_one_state_of_one_component() {
    let held = || vec![face(110, 7), face(120, 8)];
    assert!(hold(held(), PROFILE));
    assert!(hold(Vec::new(), PROFILE));
    assert!(!hold(held(), 0x8 << 32));
    assert!(!hold(vec![face(110, 7)], PROFILE));
    assert!(!hold(vec![face(120, 8), face(110, 7)], PROFILE));
    assert!(!hold(vec![face(110, 7), face(120, 7)], PROFILE));
    for change in [
        |face: &mut DesignExtrudeLimitFace| face.group_record_index = 44,
        |face: &mut DesignExtrudeLimitFace| face.target = place("3"),
        |face: &mut DesignExtrudeLimitFace| face.brep_source = "b.smbh".into(),
        |face: &mut DesignExtrudeLimitFace| face.state_id = 4,
        |face: &mut DesignExtrudeLimitFace| face.face.entity = DesignGroupEntity::Edge,
    ] {
        let mut faces = held();
        change(&mut faces[1]);
        assert!(!hold(faces, PROFILE));
    }
}
