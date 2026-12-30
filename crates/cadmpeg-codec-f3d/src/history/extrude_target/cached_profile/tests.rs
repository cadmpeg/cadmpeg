// SPDX-License-Identifier: Apache-2.0

use std::collections::HashMap;

use super::withdraw;
use crate::design::decode::operands::limit_places::{LimitPlace, LimitPlaces};
use crate::design::profiles::{PlanarProfileRef, ProfileRef};
use crate::loss::F3dLossCode;
use crate::test_support::extrusion::new_body;
use crate::test_support::history::{bounded_face_member, history_scope, operand_group_wire};
use crate::test_support::lost_reference_records::lost_selection;
use cadmpeg_core::serde_erase::json;
use cadmpeg_f3d_native::records::feature::extrude::limit_face::DesignOccurrencePlace;
use cadmpeg_f3d_native::records::feature::scope::DesignFeatureKind;
use cadmpeg_f3d_native::records::sketch_placement::SketchPlacementMatrix;
use cadmpeg_f3d_native::records::topology::construction::DesignConstructionOperandGroup;
use cadmpeg_ir::report::loss::LossNote;

const STREAM: &str = "f3d:Design/BulkStream.dat";
const SCOPE: &str = "f3d:Design/BulkStream.dat:design-parameter-scope#42";
const GROUP: &str = "f3d:Design/BulkStream.dat:design-construction-operand-group#100";
/// The role of a profile group.
const PROFILE: u64 = 0x41 << 32;
const SECOND: &str = "f3d:Design/BulkStream.dat:design-construction-operand-group#200";
const CACHED: u32 = 7300;
const FOUND: u32 = 7400;
const BESIDE: u32 = 7500;
const USE_CACHE: &str = "ENTITY_REFERENCE_LOST_USE_CACHE";

fn places() -> HashMap<String, LimitPlaces> {
    let context = "11111111-1111-1111-1111-111111111111";
    let place = || LimitPlace {
        context: context.to_owned().try_into().unwrap(),
        place: DesignOccurrencePlace {
            keys: vec![context.to_owned().try_into().unwrap()],
            placement: SketchPlacementMatrix::IDENTITY,
        },
    };
    HashMap::from([(
        GROUP.to_owned(),
        LimitPlaces {
            own: place(),
            target: place(),
            confirmed: None,
        },
    )])
}

struct Withdrawn {
    profile: ProfileRef,
    inferred: bool,
    slots: Vec<Vec<i64>>,
    places: usize,
    losses: Vec<LossNote>,
}

/// The state that [`withdraw`] leaves of `profile`, whose group has `members`,
/// each with its record and its faces. A member of a second profile group holds
/// `beside`. The first loss names `root`, the second the first member, and the
/// third another record.
fn withdrawn(marker: &str, members: &[(u32, &[i64])], profile: PlanarProfileRef) -> Withdrawn {
    withdrawn_under(GROUP, marker, members, &[], profile)
}

fn withdrawn_under(
    root: &str,
    marker: &str,
    members: &[(u32, &[i64])],
    beside: &[i64],
    profile: PlanarProfileRef,
) -> Withdrawn {
    let records = members.iter().map(|(record, _)| *record);
    let group = |id: &str, record: u32, members: &[u32]| {
        let mut wire = operand_group_wire(id, 42, members);
        wire["role"] = PROFILE.into();
        let mut group: DesignConstructionOperandGroup = json::from_value(wire).unwrap();
        group.record_index = record;
        group
    };
    let groups = [
        group(GROUP, 100, &records.collect::<Vec<_>>()),
        group(SECOND, 200, &[BESIDE]),
    ];
    let mut operands = Vec::new();
    for (ordinal, (record, slots)) in (0..).zip(members) {
        let mut operand = bounded_face_member(100, *record, ordinal);
        operand.resolved_face_slots = slots.to_vec();
        operands.push(operand);
    }
    let mut other = bounded_face_member(200, BESIDE, 0);
    other.resolved_face_slots = beside.to_vec();
    operands.push(other);
    let scope = history_scope(SCOPE, DesignFeatureKind::Extrude, 42, Some(2), Some(1));
    let mut extrusion = new_body(&scope, ProfileRef::Planar(profile));
    extrusion.inferred = true;
    let mut losses = losses(root, &operands[0].id);
    let mut places = places();
    withdraw(
        std::slice::from_mut(&mut extrusion),
        &mut operands,
        &groups,
        &lost_selection(STREAM, CACHED, marker),
        &mut places,
        &mut losses,
    );
    Withdrawn {
        profile: extrusion.profile.clone(),
        inferred: extrusion.inferred,
        slots: operands
            .into_iter()
            .take(members.len())
            .map(|operand| operand.resolved_face_slots)
            .collect(),
        places: places.len(),
        losses,
    }
}

fn losses(root: &str, member: &str) -> Vec<LossNote> {
    let order = F3dLossCode::FeatureExtrudeProfileFaceOrderAssumed;
    let own_name = F3dLossCode::FeatureFaceRecipeOwnNameAssumed;
    let note = |code: F3dLossCode, subject: &str| {
        code.note(format!("{root} and {member} select faces."))
            .about(subject)
    };
    vec![
        note(order, root),
        note(own_name, member),
        note(own_name, &format!("{member}1")),
    ]
}

fn member(record: u32) -> String {
    bounded_face_member(100, record, 0).id
}

fn faces(slots: &[i64], roots: &[&str]) -> PlanarProfileRef {
    let roots = roots.iter().map(|id| (*id).to_owned()).collect();
    PlanarProfileRef::historical_faces(1, slots.to_vec(), roots).unwrap()
}

fn native(id: &str) -> PlanarProfileRef {
    PlanarProfileRef::Native(id.to_owned())
}

fn planar(profile: PlanarProfileRef) -> ProfileRef {
    ProfileRef::Planar(profile)
}

#[test]
fn a_profile_member_that_uses_cached_geometry_selects_no_face() {
    let active = PlanarProfileRef::Faces(vec![cadmpeg_f3d_native::ids::brep_face_id(7)]);
    for profile in [faces(&[7], &[GROUP]), active] {
        let left = withdrawn(USE_CACHE, &[(CACHED, &[7])], profile);
        assert_eq!(left.profile, planar(native(GROUP)));
        assert!(!left.inferred);
        assert_eq!(left.slots, [Vec::<i64>::new()]);
        assert_eq!(left.places, 0);
        assert_eq!(left.losses, losses(GROUP, &member(CACHED))[2..]);
    }
}

#[test]
fn the_other_members_of_the_group_keep_their_faces_and_the_loss_of_their_order() {
    let members: [(u32, &[i64]); 2] = [(CACHED, &[7]), (FOUND, &[8])];
    let left = withdrawn(USE_CACHE, &members, faces(&[7, 8], &[GROUP]));
    assert_eq!(left.profile, planar(native(GROUP)));
    assert_eq!(left.slots, [vec![], vec![8]]);
    let [order, _, other] = losses(GROUP, &member(CACHED)).try_into().unwrap();
    assert_eq!(left.losses, [order, other]);
}

#[test]
fn a_profile_that_the_transition_gives_stays() {
    let members: [(u32, &[i64]); 2] = [(CACHED, &[]), (FOUND, &[8])];
    let left = withdrawn(USE_CACHE, &members, faces(&[7, 8], &[GROUP]));
    assert_eq!(left.profile, planar(faces(&[7, 8], &[GROUP])));
    assert!(left.inferred);
    assert_eq!(left.places, 0);
    assert_eq!(left.losses, losses(GROUP, &member(CACHED)));
}

#[test]
fn a_native_profile_keeps_the_loss_that_gives_its_reason() {
    let left = withdrawn(USE_CACHE, &[(CACHED, &[7])], native(GROUP));
    assert_eq!(left.profile, planar(native(GROUP)));
    assert_eq!(left.slots, [Vec::<i64>::new()]);
    let [reason, _, other] = losses(GROUP, &member(CACHED)).try_into().unwrap();
    assert_eq!(left.losses, [reason, other]);
}

#[test]
fn the_losses_of_the_root_group_go_with_the_faces_of_a_nested_group() {
    let root = &format!("{STREAM}:design-construction-operand-group#90");
    let members: [(u32, &[i64]); 1] = [(CACHED, &[7])];
    let left = withdrawn_under(root, USE_CACHE, &members, &[], faces(&[7], &[root]));
    assert_eq!(left.profile, planar(native(root)));
    assert_eq!(left.losses, losses(root, &member(CACHED))[2..]);
}

#[test]
fn a_profile_of_several_groups_becomes_the_profile_of_the_feature() {
    for (beside, first) in [(&[8][..], 0), (&[], 1)] {
        let left = withdrawn_under(
            GROUP,
            USE_CACHE,
            &[(CACHED, &[7])],
            beside,
            faces(&[7, 8], &[GROUP, SECOND]),
        );
        assert_eq!(left.profile, planar(native(SCOPE)));
        let mut expected = losses(GROUP, &member(CACHED));
        expected.remove(1);
        assert_eq!(left.losses, expected[first..], "{beside:?}");
    }
}

#[test]
fn a_member_without_cached_geometry_keeps_its_face() {
    for (marker, record) in [("FACE_REFERENCE_LOST", CACHED), (USE_CACHE, FOUND)] {
        let left = withdrawn(marker, &[(record, &[7])], faces(&[7], &[GROUP]));
        assert_eq!(left.profile, planar(faces(&[7], &[GROUP])), "{marker}");
        assert!(left.inferred);
        assert_eq!(left.slots, [vec![7]]);
        assert_eq!(left.places, 1);
        assert_eq!(left.losses, losses(GROUP, &member(record)));
    }
}
