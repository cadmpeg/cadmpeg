// SPDX-License-Identifier: Apache-2.0
//! The targets of an Extrude in other occurrences that no face of its design
//! resolves.

use cadmpeg_core::serde_erase::json;

use crate::validate::parameter_scopes::extrude_outside_targets_hold;
use cadmpeg_f3d_native::records::feature::extrude::limit_face::{
    DesignExtrudeOutsideTarget, DesignFaceName, DesignOccurrencePlace,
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
use cadmpeg_ir::math::Vector3;
use cadmpeg_ir::scalar::FinitePoint3;
use cadmpeg_ir::scalar::UnitVector3;

fn place(key: &str) -> DesignOccurrencePlace {
    DesignOccurrencePlace {
        keys: vec![key.to_owned().try_into().unwrap()],
        placement: SketchPlacementMatrix::IDENTITY,
    }
}

fn outside() -> DesignExtrudeOutsideTarget {
    DesignExtrudeOutsideTarget {
        group_record_index: 43,
        record_index: 110,
        own: place("1"),
        target: place("2"),
        names: vec![DesignFaceName {
            token: "4".into(),
            token_integer: 0,
            discriminator: 0,
            design_reference: 71,
        }],
        end_origin: FinitePoint3::ZERO,
        end_normal: UnitVector3::normalized(Vector3::new(0.0, 0.0, 1.0)).unwrap(),
    }
}

fn hold(targets: Vec<DesignExtrudeOutsideTarget>, usage: DesignExtrudeFaceRole) -> bool {
    let mut scope =
        DesignParameterScope::try_empty("f3d:test:scope#42", DesignFeatureKind::Extrude, 42)
            .unwrap();
    let DesignScopePayloadMut::Extrude(payload) = scope.payload_mut() else {
        panic!("an Extrude scope");
    };
    *payload = Some(DesignExtrudeScope {
        extrude_outside_targets: targets,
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
    extrude_outside_targets_hold(&scope, &std::iter::once(&group))
}

#[test]
fn an_outside_target_names_the_member_of_a_termination_group_and_its_face() {
    use DesignExtrudeFaceRole::{Start, Termination};

    assert!(hold(vec![outside()], Termination));
    assert!(!hold(vec![outside()], Start));
    assert!(!hold(vec![outside(), outside()], Termination));
    for change in [
        |outside: &mut DesignExtrudeOutsideTarget| outside.group_record_index = 44,
        |outside: &mut DesignExtrudeOutsideTarget| outside.record_index = 111,
        |outside: &mut DesignExtrudeOutsideTarget| outside.target = place("1"),
        |outside: &mut DesignExtrudeOutsideTarget| outside.names.clear(),
    ] {
        let mut changed = outside();
        change(&mut changed);
        assert!(!hold(vec![changed], Termination));
    }
}
