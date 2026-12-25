// SPDX-License-Identifier: Apache-2.0
//! The limit faces of an Extrude in other components.

use cadmpeg_core::serde_erase::json;

use crate::validate::parameter_scopes::extrude_limit_faces_hold;
use cadmpeg_f3d_native::records::feature::extrude::limit_face::{
    DesignExtrudeLimitFace, DesignOccurrencePlace,
};
use cadmpeg_f3d_native::records::feature::input_state::DesignInputEntity;
use cadmpeg_f3d_native::records::feature::scope::DesignScopePayloadMut;
use cadmpeg_f3d_native::records::feature::scope::{
    DesignExtrudeScope, DesignFeatureKind, DesignParameterScope,
};
use cadmpeg_f3d_native::records::identity::Located;
use cadmpeg_f3d_native::records::sketch_placement::SketchPlacementMatrix;
use cadmpeg_f3d_native::records::topology::construction::{
    DesignConstructionOperandGroup, DesignConstructionOperandRole, DesignGroupEntity,
};
use cadmpeg_f3d_native::records::topology::extrude_selection::{
    DesignExtrudeFaceEncoding, DesignExtrudeFaceRole,
};

fn place(key: &str) -> DesignOccurrencePlace {
    DesignOccurrencePlace {
        keys: vec![key.to_owned().try_into().unwrap()],
        placement: SketchPlacementMatrix::IDENTITY,
    }
}

fn limit() -> DesignExtrudeLimitFace {
    DesignExtrudeLimitFace {
        group_record_index: 43,
        record_index: 110,
        own: place("1"),
        target: place("2"),
        brep_source: "a.smbh".into(),
        state_id: 3,
        face: DesignInputEntity {
            entity: DesignGroupEntity::Face,
            slot: 7,
            witness: cadmpeg_ir::design::selection::Witness::default(),
            reversed: false,
            plain_edge: false,
        },
        by_own_name: false,
    }
}

fn hold(limits: Vec<DesignExtrudeLimitFace>, usage: DesignExtrudeFaceRole) -> bool {
    let mut scope =
        DesignParameterScope::try_empty("f3d:test:scope#42", DesignFeatureKind::Extrude, 42)
            .unwrap();
    let DesignScopePayloadMut::Extrude(payload) = scope.payload_mut() else {
        panic!("an Extrude scope");
    };
    *payload = Some(DesignExtrudeScope {
        extrude_limit_faces: limits,
        ..DesignExtrudeScope::default()
    });
    let mut group: DesignConstructionOperandGroup = json::from_value(
        crate::test_support::history::operand_group_wire("f3d:test:group#43", 42, &[110]),
    )
    .unwrap();
    group.operand_role = DesignConstructionOperandRole::ExtrudeFaces {
        encoding: DesignExtrudeFaceEncoding::Faces,
        usage,
    };
    group.frame.auxiliary_records = [100, 103]
        .map(|value| Located { value, offset: 0 })
        .to_vec();
    extrude_limit_faces_hold(&scope, &std::iter::once(&group))
}

#[test]
fn a_limit_face_names_the_member_of_a_termination_group_and_another_occurrence() {
    use DesignExtrudeFaceRole::{Start, Termination};

    assert!(hold(vec![limit()], Termination));
    assert!(!hold(vec![limit()], Start));
    assert!(!hold(vec![limit(), limit()], Termination));
    for change in [
        |limit: &mut DesignExtrudeLimitFace| limit.group_record_index = 44,
        |limit: &mut DesignExtrudeLimitFace| limit.record_index = 111,
        |limit: &mut DesignExtrudeLimitFace| limit.target = place("1"),
        |limit: &mut DesignExtrudeLimitFace| {
            limit.own = place("aaaaaaaa-1111-1111-1111-111111111111");
            limit.target = place("AAAAAAAA-1111-1111-1111-111111111111");
        },
        |limit: &mut DesignExtrudeLimitFace| limit.face.entity = DesignGroupEntity::Edge,
    ] {
        let mut changed = limit();
        change(&mut changed);
        assert!(!hold(vec![changed], Termination));
    }
}
