// SPDX-License-Identifier: Apache-2.0
//! The limit vertices of an Extrude in other occurrences.

use cadmpeg_core::serde_erase::json;

use crate::validate::parameter_scopes::extrude_limit_vertices_hold;
use cadmpeg_f3d_native::records::feature::extrude::limit_face::{
    DesignExtrudeLimitVertex, DesignOccurrencePlace,
};
use cadmpeg_f3d_native::records::feature::scope::{
    DesignExtrudeScope, DesignFeatureKind, DesignParameterScope, DesignScopePayloadMut,
};
use cadmpeg_f3d_native::records::identity::Located;
use cadmpeg_f3d_native::records::sketch_placement::SketchPlacementMatrix;
use cadmpeg_f3d_native::records::topology::construction::{
    DesignConstructionOperandGroup, DesignConstructionOperandRole,
};
use cadmpeg_f3d_native::records::topology::extrude_selection::{
    DesignExtrudeFaceEncoding, DesignExtrudeFaceRole,
};
use cadmpeg_ir::scalar::FinitePoint3;
use cadmpeg_ir::scalar::FiniteReal;

fn place(key: &str) -> DesignOccurrencePlace {
    DesignOccurrencePlace {
        keys: vec![key.to_owned().try_into().unwrap()],
        placement: SketchPlacementMatrix::IDENTITY,
    }
}

fn limit() -> DesignExtrudeLimitVertex {
    DesignExtrudeLimitVertex {
        group_record_index: 43,
        record_index: 110,
        own: place("1"),
        target: place("2"),
        brep_source: "a.smbh".into(),
        state_id: 3,
        slot: 7,
        position: FinitePoint3::ZERO,
        height: FiniteReal::new(0.0).unwrap(),
    }
}

fn hold(limits: Vec<DesignExtrudeLimitVertex>, usage: DesignExtrudeFaceRole) -> bool {
    let mut scope =
        DesignParameterScope::try_empty("f3d:test:scope#42", DesignFeatureKind::Extrude, 42)
            .unwrap();
    let DesignScopePayloadMut::Extrude(payload) = scope.payload_mut() else {
        panic!("an Extrude scope");
    };
    *payload = Some(DesignExtrudeScope {
        extrude_limit_vertices: limits,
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
    extrude_limit_vertices_hold(&scope, &std::iter::once(&group))
}

#[test]
fn a_limit_vertex_names_the_member_of_a_termination_group_and_another_occurrence() {
    use DesignExtrudeFaceRole::{Start, Termination};

    assert!(hold(vec![limit()], Termination));
    assert!(!hold(vec![limit()], Start));
    assert!(!hold(vec![limit(), limit()], Termination));
    for change in [
        |limit: &mut DesignExtrudeLimitVertex| limit.group_record_index = 44,
        |limit: &mut DesignExtrudeLimitVertex| limit.record_index = 111,
        |limit: &mut DesignExtrudeLimitVertex| limit.target = place("1"),
        |limit: &mut DesignExtrudeLimitVertex| limit.slot = -1,
    ] {
        let mut changed = limit();
        change(&mut changed);
        assert!(!hold(vec![changed], Termination));
    }
}
