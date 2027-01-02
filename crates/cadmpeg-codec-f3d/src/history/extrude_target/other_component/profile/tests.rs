// SPDX-License-Identifier: Apache-2.0
use super::super::tests::{
    history, history_id, naming_space, operand, other_component, own_component, place,
    source_scope, AUTHORED, EXTRUDE_RECORD, GROUP, OWN, SOURCE_RECORD, STREAM, TARGET,
};
use super::super::{Inputs, LimitFaces, Withdrawn};
use super::bind;
use crate::design::decode::operands::limit_places::LimitPlaces;
use crate::design::extrude_travel::{TravelEnd, TravelSides};
use crate::design::profile_select::face_profile_sets::disputed;
use crate::design::profiles::{PlanarProfileRef, ProfileRef};
use crate::history::deleted_named_face::search_exhausted;
use crate::history::extrude_target::cached_profile::{withdraw, FaceSources};
use crate::history::extrude_target::tests::state;
use crate::history::face_operand_history::{bind_face_operand_history_candidates, UnnamedFaces};
use crate::history::face_recipe::boundary_search_exhausted;
use crate::history::limit_face::bound_face_loss;
use crate::loss::F3dLossCode;
use crate::test_support::extrusion::{extrusion, travel};
use crate::test_support::history::{
    authored_timeline, bounded_face_member, copied_body, drafted_histories, face_name_tag,
    linked_state, operand_group_wire,
};
use crate::test_support::lost_reference_records::lost_selection;
use cadmpeg_core::serde_erase::json;
use cadmpeg_f3d_native::history_records::{AsmHistoricalTopology, AsmHistory};
use cadmpeg_f3d_native::ids::native_stream;
use cadmpeg_f3d_native::records::feature::extrude::DesignExtrudeOperation;
use cadmpeg_f3d_native::records::topology::construction::DesignConstructionOperandGroup;
use cadmpeg_f3d_native::records::topology::face::DesignFaceOperand;
use cadmpeg_ir::report::loss::LossNote;
use std::collections::HashMap;

/// The role of a profile group.
const PROFILE: u64 = 0x41 << 32;

fn profile_group(operands: &[DesignFaceOperand]) -> DesignConstructionOperandGroup {
    let members = operands
        .iter()
        .map(DesignFaceOperand::record_index)
        .collect::<Vec<_>>();
    let mut wire = operand_group_wire(GROUP, EXTRUDE_RECORD, &members);
    wire["role"] = PROFILE.into();
    let mut group: DesignConstructionOperandGroup = json::from_value(wire).unwrap();
    group.record_index = 100;
    group
}

/// The losses that the history of the Extrude leaves about `group` and
/// `operand`.
fn own_history_losses(group: &str, operand: &str) -> Vec<LossNote> {
    vec![
        disputed(group, "two selections that can be the profile differ"),
        bound_face_loss(operand, 500, 501),
        search_exhausted(operand, "comparing the faces that its names give"),
        boundary_search_exhausted(operand),
    ]
}

/// The faces of the profile group of `operands`, and whether the losses about
/// the group and its first member are gone.
fn run(operands: &[DesignFaceOperand], order: [u32; 2]) -> (LimitFaces, bool) {
    let native = PlanarProfileRef::Native(GROUP.into());
    let (faces, settled, _, _) = run_from(native, operands, order, false);
    (faces, settled)
}

/// As [`run`], for an Extrude that holds `profile`, with the profile and the
/// operands that it leaves. With `second_group` the Extrude has a further profile
/// group, which has no places.
fn run_from(
    profile: PlanarProfileRef,
    operands: &[DesignFaceOperand],
    order: [u32; 2],
    second_group: bool,
) -> (LimitFaces, bool, ProfileRef, Vec<DesignFaceOperand>) {
    let mut operands = operands.to_vec();
    let member = operands[0].id.clone();
    let others = own_history_losses(&format!("{GROUP}1"), &format!("{member}1"));
    let mut losses = own_history_losses(GROUP, &member);
    losses.extend(others.clone());
    let all = losses.clone();
    let histories = [other_component(), own_component(5.0)];
    let (faces, profile) = run_in(
        &histories,
        (profile, second_group),
        &mut operands,
        order,
        &mut losses,
    );
    let settled = losses == others;
    assert!(settled || losses == all, "{losses:?}");
    (faces, settled, profile, operands)
}

/// The faces and the profile of an Extrude between the states of `histories`,
/// the other component and the own one.
fn run_in(
    histories: &[AsmHistory],
    (profile, second_group): (PlanarProfileRef, bool),
    operands: &mut [DesignFaceOperand],
    order: [u32; 2],
    losses: &mut Vec<LossNote>,
) -> (LimitFaces, ProfileRef) {
    let extrude = source_scope(EXTRUDE_RECORD, 2);
    let source = source_scope(SOURCE_RECORD, 3);
    let scope_histories = crate::test_support::history::settled_histories([
        (extrude.id.clone(), history_id("b")),
        (source.id.clone(), history_id("a")),
    ]);
    let scopes = [extrude, source];
    let mut groups = vec![profile_group(operands)];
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
    let faces = bind(
        std::slice::from_mut(&mut extrusion),
        operands,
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
            order: crate::design::test_support::order_of(&[authored_timeline(
                STREAM,
                &order.map(u64::from),
            )]),
            histories,
            scope_histories: &scope_histories,
            linear_tolerance: 1.0e-8,
            angular_tolerance: 1.0e-9,
            state_indexes: &crate::history::state_index::StateIndexStore::default(),
        },
        losses,
    )
    .unwrap();
    (faces, extrusion.profile)
}

/// The own history holds the named body and a copy of it with some of the
/// names. The other component holds the named body alone.
#[test]
fn the_face_of_the_other_component_settles_the_loss_that_the_own_history_leaves() {
    let (recipe, topology) = copied_body();
    let mut operand = bounded_face_member(100, 110, 0);
    operand.scope_reference_ordinal = 0;
    operand.recipe_prefix_bytes = recipe.recipe_prefix_bytes;
    operand.recipe_references = recipe.recipe_references;
    operand.recipe_program = recipe.recipe_program;
    operand.recipe_nodes = recipe.recipe_nodes;

    let named = topology
        .persistent_subentity_tags
        .iter()
        .filter(|tag| tag.entity_ref < 104)
        .cloned()
        .collect();
    let source = other_component();
    let mut planes = AsmHistoricalTopology::clone(&source.topology(&source.states()[0]).unwrap());
    planes.persistent_subentity_tags = named;
    let bound_to = |state_id, link| {
        let mut state = linked_state(state_id, link);
        state.1 = Some(topology.clone());
        state
    };
    let histories = [
        history(
            "a",
            vec![state(3, planes), state(2, AsmHistoricalTopology::default())],
        ),
        history("b", vec![bound_to(2, Some(1)), bound_to(1, None)]),
    ];

    let extrude = source_scope(EXTRUDE_RECORD, 2);
    let mut operands = [operand];
    let group = profile_group(&operands);
    let mut losses = crate::test_support::with_decode_context(|ctx| {
        bind_face_operand_history_candidates(
            ctx,
            &mut operands,
            std::slice::from_ref(&extrude),
            &[group],
            &[],
            &histories,
            &drafted_histories([(extrude.id.clone(), history_id("b"))]),
        )
    })
    .unwrap();
    assert_eq!(operands[0].resolved_face_slots, [104]);
    let [loss] = losses.as_slice() else {
        panic!("one loss: {losses:?}");
    };
    assert_eq!(
        loss.code,
        F3dLossCode::FeatureExtrudeFaceRecipeBoundFaceAssumed.kind()
    );

    let own = PlanarProfileRef::historical_faces(1, vec![104], vec![GROUP.into()]).unwrap();
    let (faces, profile) = run_in(
        &histories,
        (own, false),
        &mut operands,
        AUTHORED,
        &mut losses,
    );
    let [(_, face)] = faces.as_slice() else {
        panic!("one profile face: {faces:?}");
    };
    assert_eq!((face.brep_source.as_str(), face.face.slot), ("a.smbh", 100));
    assert_eq!(
        profile,
        ProfileRef::Planar(PlanarProfileRef::Native(GROUP.into()))
    );
    assert!(losses.is_empty(), "{losses:?}");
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
fn a_profile_member_that_a_later_feature_changes_takes_the_face_before_it() {
    let mut operand = operand();
    let mut change = operand.recipe_references[0].clone();
    change.design_reference = -7;
    operand.recipe_references.insert(1, change);
    let source = other_component();
    let mut planes = AsmHistoricalTopology::clone(&source.topology(&source.states()[0]).unwrap());
    planes
        .persistent_subentity_tags
        .push(face_name_tag(103, "face0", &[0, 9]));
    let histories = [
        history(
            "a",
            vec![state(3, planes), state(2, AsmHistoricalTopology::default())],
        ),
        own_component(5.0),
    ];
    let native = PlanarProfileRef::Native(GROUP.into());
    let (faces, _) = run_in(
        &histories,
        (native, false),
        &mut [operand],
        AUTHORED,
        &mut Vec::new(),
    );
    let [(_, face)] = faces.as_slice() else {
        panic!("one profile face: {faces:?}");
    };
    assert_eq!((face.brep_source.as_str(), face.face.slot), ("a.smbh", 100));
}

#[test]
fn a_face_of_the_other_component_replaces_one_of_the_history_of_the_extrude() {
    for (order, replaced) in [(AUTHORED, true), ([EXTRUDE_RECORD, SOURCE_RECORD], false)] {
        let mut operand = operand();
        operand.resolved_face_slots = vec![500];
        operand.resolved_active_face = None;
        let own = PlanarProfileRef::historical_faces(1, vec![500], vec![GROUP.into()]).unwrap();
        let (faces, settled, profile, operands) = run_from(own.clone(), &[operand], order, false);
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
        let mut operands = [operand()];
        operands[0].resolved_face_slots = vec![500];
        operands[0].resolved_active_face = None;
        let member = operands[0].id.clone();
        let lost = lost_selection(
            native_stream(&member).unwrap(),
            operands[0].record_index(),
            "ENTITY_REFERENCE_LOST_USE_CACHE",
        );
        let own = PlanarProfileRef::historical_faces(1, vec![500], vec![GROUP.into()]).unwrap();
        let native = PlanarProfileRef::Native(GROUP.into());
        let scope = source_scope(EXTRUDE_RECORD, 2);
        let end = TravelEnd::Distance {
            length: 5.0,
            drafted: false,
        };
        let mut extrusion = extrusion(
            &scope,
            ProfileRef::Planar(own),
            travel(DesignExtrudeOperation::NewBody, TravelSides::One(end)),
        );
        let mut losses = own_history_losses(GROUP, &member);
        withdraw(
            std::slice::from_mut(&mut extrusion),
            &mut operands,
            &[profile_group(&[operand()])],
            &FaceSources {
                lost: &lost,
                unnamed: &UnnamedFaces::default(),
            },
            &mut losses,
        );
        assert_eq!(extrusion.profile, ProfileRef::Planar(native.clone()));
        assert!(losses.is_empty() && operands[0].resolved_face_slots.is_empty());

        let histories = [other_component(), own_component(5.0)];
        let profile = (native.clone(), false);
        let (faces, profile) = run_in(&histories, profile, &mut operands, order, &mut losses);
        let slots = faces.iter().map(|(_, face)| face.face.slot);
        assert_eq!(slots.collect::<Vec<_>>(), vec![100; named]);
        assert_eq!(profile, ProfileRef::Planar(native));
        assert!(losses.is_empty());
    }
}

#[test]
fn a_profile_group_beside_another_one_stays_as_it_is() {
    let native = PlanarProfileRef::Native(GROUP.into());
    let (faces, settled, _, operands) = run_from(native, &[operand()], AUTHORED, true);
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
