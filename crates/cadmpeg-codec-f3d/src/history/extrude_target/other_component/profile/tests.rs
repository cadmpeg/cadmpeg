// SPDX-License-Identifier: Apache-2.0
use super::super::tests::{
    history_id, naming_space, operand, other_component, own_component, place, source_scope,
    AUTHORED, EXTRUDE_RECORD, GROUP, OWN, SOURCE_RECORD, STREAM, TARGET,
};
use super::super::{Inputs, LimitFaces, Withdrawn};
use super::bind;
use crate::design::decode::operands::limit_places::LimitPlaces;
use crate::design::extrude_travel::{TravelEnd, TravelSides};
use crate::design::profiles::{PlanarProfileRef, ProfileRef};
use crate::loss::F3dLossCode;
use crate::records::feature::extrude::DesignExtrudeOperation;
use crate::records::topology::construction::DesignConstructionOperandGroup;
use crate::records::topology::face::DesignFaceOperand;
use crate::test_support::extrusion::{extrusion, travel};
use crate::test_support::history::{authored_timeline, bounded_face_member, operand_group_wire};
use cadmpeg_core::serde_erase::json;
use std::collections::HashMap;

/// The faces of the profile group of `operands`, and whether the reason that
/// kept the group native is gone.
fn run(operands: &[DesignFaceOperand], order: [u32; 2]) -> (LimitFaces, bool) {
    let extrude = source_scope(EXTRUDE_RECORD, 2);
    let source = source_scope(SOURCE_RECORD, 3);
    let scope_histories = HashMap::from([
        (extrude.id.clone(), history_id("b")),
        (source.id.clone(), history_id("a")),
    ]);
    let scopes = [extrude, source];
    let members = operands
        .iter()
        .map(DesignFaceOperand::record_index)
        .collect::<Vec<_>>();
    let mut group: DesignConstructionOperandGroup =
        json::from_value(operand_group_wire(GROUP, EXTRUDE_RECORD, &members)).unwrap();
    group.record_index = 100;
    let end = TravelEnd::Distance {
        length: 5.0,
        drafted: false,
    };
    let extrusion = extrusion(
        &scopes[0],
        ProfileRef::Planar(PlanarProfileRef::Native(GROUP.into())),
        travel(DesignExtrudeOperation::NewBody, TravelSides::One(end)),
    );
    let code = F3dLossCode::FeatureExtrudeProfileGroupNative;
    let other = code.note("Extrude profile group other stays native: a reason.");
    let mut losses = vec![
        code.note(format!(
            "Extrude profile group {GROUP} stays native: a reason."
        )),
        other.clone(),
    ];
    let faces = bind(
        std::slice::from_ref(&extrusion),
        operands,
        &HashMap::from([(
            GROUP.to_owned(),
            LimitPlaces {
                own: place(OWN, 1.0),
                target: place(TARGET, 1.7),
            },
        )]),
        &Inputs {
            sketches: &[],
            groups: &[group],
            places: &HashMap::new(),
            withdrawn: &Withdrawn::new(),
            naming_spaces: &[naming_space(20, TARGET, "a"), naming_space(30, OWN, "b")],
            scopes: &scopes,
            timelines: &[authored_timeline(STREAM, &order.map(u64::from))],
            histories: &[other_component(), own_component(5.0)],
            scope_histories: &scope_histories,
            linear_tolerance: 1.0e-8,
            angular_tolerance: 1.0e-9,
        },
        &mut losses,
    )
    .unwrap();
    assert!(losses.contains(&other));
    (faces, losses.len() == 1)
}

#[test]
fn a_profile_member_takes_the_face_that_it_names_in_the_other_component() {
    let mut names_own_face = operand();
    names_own_face.recipe_references[0].candidate_faces = vec![crate::ids::brep_face_id(500)];
    for operand in [operand(), names_own_face] {
        let (faces, settled) = run(&[operand], AUTHORED);
        let [(scope, face)] = faces.as_slice() else {
            panic!("one profile face: {faces:?}");
        };
        assert_eq!(*scope, format!("{STREAM}:scope#{EXTRUDE_RECORD}"));
        assert_eq!((face.group_record_index, face.record_index), (100, 110));
        assert_eq!((face.brep_source.as_str(), face.state_id), ("a.smbh", 3));
        assert_eq!((face.face.slot, face.face.reversed), (100, true));
        assert_eq!(face.own.keys[0].as_str(), OWN);
        assert_eq!(face.target.keys[0].as_str(), TARGET);
        assert!(face.by_own_name && settled);
    }
}

#[test]
fn a_profile_with_a_member_that_names_no_face_of_its_own_stays_native() {
    let mut nameless = operand();
    for reference in &mut nameless.recipe_references {
        reference.token = "gone".into();
    }
    let first = operand();
    let mut second = bounded_face_member(100, 120, 1);
    second
        .recipe_prefix_bytes
        .clone_from(&first.recipe_prefix_bytes);
    second
        .recipe_references
        .clone_from(&first.recipe_references);
    second.recipe_program.clone_from(&first.recipe_program);
    second.recipe_nodes.clone_from(&first.recipe_nodes);

    for (operands, order) in [
        (vec![operand()], [EXTRUDE_RECORD, SOURCE_RECORD]),
        (vec![nameless], AUTHORED),
        (vec![first, second], AUTHORED),
    ] {
        let (faces, settled) = run(&operands, order);
        assert!(faces.is_empty() && !settled, "{faces:?}");
    }
}
