// SPDX-License-Identifier: Apache-2.0
//! The end of an Extrude that its end face shows.

use cadmpeg_core::serde_erase::json;

use crate::test_support::extrusion::prologue;
use crate::validate::parameter_scopes::extrude_shown_end_holds;
use cadmpeg_f3d_native::records::feature::extrude::limit_face::DesignExtrudeShownEnd;
use cadmpeg_f3d_native::records::feature::extrude::{DesignExtrudeExtent, DesignExtrudeStart};
use cadmpeg_f3d_native::records::feature::scope::{
    DesignExtrudeScope, DesignFeatureKind, DesignParameterScope, DesignScopePayloadMut,
};
use cadmpeg_f3d_native::records::topology::construction::{
    DesignConstructionOperandGroup, DesignConstructionOperandRole,
};
use cadmpeg_f3d_native::records::topology::extrude_selection::{
    DesignExtrudeFaceEncoding, DesignExtrudeFaceRole,
};
use cadmpeg_ir::scalar::FiniteReal;

fn end() -> DesignExtrudeShownEnd {
    DesignExtrudeShownEnd {
        group_record_index: 43,
        record_index: 110,
        height: FiniteReal::new(6.0).unwrap(),
    }
}

fn holds(
    end: Option<DesignExtrudeShownEnd>,
    usage: DesignExtrudeFaceRole,
    extent: DesignExtrudeExtent,
) -> bool {
    let mut scope =
        DesignParameterScope::try_empty("f3d:test:scope#42", DesignFeatureKind::Extrude, 42)
            .unwrap();
    let DesignScopePayloadMut::Extrude(payload) = scope.payload_mut() else {
        panic!("an Extrude scope");
    };
    *payload = Some(DesignExtrudeScope {
        extrude_prologue: Some(prologue(extent, DesignExtrudeStart::ProfilePlane)),
        extrude_shown_end: end,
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
    extrude_shown_end_holds(&scope, &std::iter::once(&group))
}

#[test]
fn a_shown_end_names_the_member_of_a_termination_group_away_from_the_profile() {
    use DesignExtrudeExtent::{OneSidedToFace, TwoSidedToFaces};
    use DesignExtrudeFaceRole::{Start, Termination};

    assert!(holds(None, Start, TwoSidedToFaces));
    assert!(holds(Some(end()), Termination, OneSidedToFace));
    assert!(!holds(Some(end()), Start, OneSidedToFace));
    assert!(!holds(Some(end()), Termination, TwoSidedToFaces));
    for change in [
        |end: &mut DesignExtrudeShownEnd| end.group_record_index = 44,
        |end: &mut DesignExtrudeShownEnd| end.record_index = 111,
        |end: &mut DesignExtrudeShownEnd| end.height = FiniteReal::new(0.0).unwrap(),
    ] {
        let mut changed = end();
        change(&mut changed);
        assert!(!holds(Some(changed), Termination, OneSidedToFace));
    }
}
