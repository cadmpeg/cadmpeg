// SPDX-License-Identifier: Apache-2.0
use super::super::tests::{
    history_id, naming_space, operand, other_component, own_component, place, source_scope,
    AUTHORED, EXTRUDE_RECORD, GROUP, OWN, SOURCE_RECORD, STREAM, TARGET,
};
use super::super::{Inputs, LimitFaces, Withdrawn};
use super::bind;
use crate::design::decode::operands::limit_places::LimitPlaces;
use crate::design::decode::operands::lost_references::LostReferences;
use crate::design::extrude_travel::{TravelEnd, TravelSides};
use crate::design::profiles::{PlanarProfileRef, ProfileRef};
use crate::history::extrude_target::cached_profile::withdraw;
use crate::loss::F3dLossCode;
use crate::test_support::extrusion::{extrusion, travel};
use crate::test_support::history::{authored_timeline, bounded_face_member, operand_group_wire};
use crate::test_support::lost_reference_records::lost_selection;
use cadmpeg_core::serde_erase::json;
use cadmpeg_f3d_native::ids::native_stream;
use cadmpeg_f3d_native::records::feature::extrude::DesignExtrudeOperation;
use cadmpeg_f3d_native::records::topology::construction::DesignConstructionOperandGroup;
use cadmpeg_f3d_native::records::topology::face::DesignFaceOperand;
use std::collections::HashMap;

/// The role of a profile group.
const PROFILE: u64 = 0x41 << 32;

/// The faces of the profile group of `operands`, and whether the losses about
/// the group and its first member are gone.
fn run(operands: &[DesignFaceOperand], order: [u32; 2]) -> (LimitFaces, bool) {
    let native = PlanarProfileRef::Native(GROUP.into());
    let (faces, settled, _, _) =
        run_from(native, operands, order, false, &LostReferences::default());
    (faces, settled)
}

/// As [`run`], for an Extrude that holds `profile`, with the profile and the
/// operands that it leaves. With `second_group` the Extrude has a further profile
/// group, which has no places. The faces of the selections in `lost` go first.
fn run_from(
    profile: PlanarProfileRef,
    operands: &[DesignFaceOperand],
    order: [u32; 2],
    second_group: bool,
    lost: &LostReferences,
) -> (LimitFaces, bool, ProfileRef, Vec<DesignFaceOperand>) {
    let mut operands = operands.to_vec();
    let extrude = source_scope(EXTRUDE_RECORD, 2);
    let source = source_scope(SOURCE_RECORD, 3);
    let scope_histories = crate::test_support::history::settled_histories([
        (extrude.id.clone(), history_id("b")),
        (source.id.clone(), history_id("a")),
    ]);
    let scopes = [extrude, source];
    let members = operands
        .iter()
        .map(DesignFaceOperand::record_index)
        .collect::<Vec<_>>();
    let mut wire = operand_group_wire(GROUP, EXTRUDE_RECORD, &members);
    wire["role"] = PROFILE.into();
    let mut group: DesignConstructionOperandGroup = json::from_value(wire).unwrap();
    group.record_index = 100;
    let mut groups = vec![group];
    if second_group {
        let mut other = groups[0].clone();
        other.id = format!("{GROUP}2");
        other.record_index = 200;
        groups.push(other);
    }
    let end = TravelEnd::Distance {
        length: 5.0,
        drafted: false,
    };
    let mut extrusion = extrusion(
        &scopes[0],
        ProfileRef::Planar(profile),
        travel(DesignExtrudeOperation::NewBody, TravelSides::One(end)),
    );
    let code = F3dLossCode::FeatureExtrudeProfileGroupNative;
    let member = operands[0].id.clone();
    let note = |subject: &str| {
        code.note(format!("{GROUP} and {member} are not read."))
            .about(subject)
    };
    let others = [note(&format!("{GROUP}1")), note(&format!("{member}1"))];
    let mut losses = vec![note(GROUP), note(&member)];
    losses.extend(others.clone());
    withdraw(
        std::slice::from_mut(&mut extrusion),
        &mut operands,
        &groups,
        lost,
        &mut losses,
    );
    let faces = bind(
        std::slice::from_mut(&mut extrusion),
        &mut operands,
        &HashMap::from([(
            GROUP.to_owned(),
            LimitPlaces {
                own: place(OWN, 1.0),
                target: place(TARGET, 1.7),
                confirmed: None,
            },
        )]),
        &Inputs {
            sketches: &[],
            groups: &groups,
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
    let settled = losses == others;
    assert!(settled || losses.len() == 4, "{losses:?}");
    let profile = extrusion.profile.clone();
    (faces, settled, profile, operands)
}

#[test]
fn a_profile_member_takes_the_face_that_it_names_in_the_other_component() {
    let mut names_own_face = operand();
    names_own_face.recipe_references[0].candidate_faces =
        vec![cadmpeg_f3d_native::ids::brep_face_id(500)];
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
fn a_face_of_the_other_component_replaces_one_of_the_history_of_the_extrude() {
    for (order, replaced) in [(AUTHORED, true), ([EXTRUDE_RECORD, SOURCE_RECORD], false)] {
        let mut operand = operand();
        operand.resolved_face_slots = vec![500];
        operand.resolved_active_face = None;
        let own = PlanarProfileRef::historical_faces(1, vec![500], vec![GROUP.into()]).unwrap();
        let (faces, settled, profile, operands) = run_from(
            own.clone(),
            &[operand],
            order,
            false,
            &LostReferences::default(),
        );
        assert_eq!((faces.len(), settled), (usize::from(replaced), replaced));
        assert_eq!(operands[0].resolved_face_slots.is_empty(), replaced);
        let native = PlanarProfileRef::Native(GROUP.into());
        let expected = if replaced { native } else { own };
        assert_eq!(profile, ProfileRef::Planar(expected));
    }
}

#[test]
fn a_member_that_uses_cached_geometry_keeps_its_face_of_the_other_component() {
    for (order, named) in [(AUTHORED, 1), ([EXTRUDE_RECORD, SOURCE_RECORD], 0)] {
        let mut operand = operand();
        operand.resolved_face_slots = vec![500];
        operand.resolved_active_face = None;
        let stream = native_stream(&operand.id).unwrap();
        let lost = lost_selection(
            stream,
            operand.record_index(),
            "ENTITY_REFERENCE_LOST_USE_CACHE",
        );
        let own = PlanarProfileRef::historical_faces(1, vec![500], vec![GROUP.into()]).unwrap();
        let (faces, settled, profile, operands) = run_from(own, &[operand], order, false, &lost);
        let slots = faces.iter().map(|(_, face)| face.face.slot);
        assert_eq!(slots.collect::<Vec<_>>(), vec![100; named]);
        assert!(settled && operands[0].resolved_face_slots.is_empty());
        let native = PlanarProfileRef::Native(GROUP.into());
        assert_eq!(profile, ProfileRef::Planar(native));
    }
}

#[test]
fn a_profile_group_beside_another_one_stays_as_it_is() {
    let native = PlanarProfileRef::Native(GROUP.into());
    let (faces, settled, _, operands) = run_from(
        native,
        &[operand()],
        AUTHORED,
        true,
        &LostReferences::default(),
    );
    assert!(faces.is_empty() && !settled, "{faces:?}");
    assert_eq!(operands, [operand()]);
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
