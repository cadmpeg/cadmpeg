// SPDX-License-Identifier: Apache-2.0

use super::{withdraw, FaceSources};
use crate::design::profiles::{PlanarProfileRef, ProfileRef};
use crate::history::face_operand_history::UnnamedFaces;
use crate::loss::F3dLossCode;
use crate::test_support::extrusion::new_body;
use crate::test_support::history::{bounded_face_member, history_scope, operand_group_wire};
use crate::test_support::lost_reference_records::lost_selection;
use cadmpeg_core::serde_erase::json;
use cadmpeg_f3d_native::records::feature::scope::DesignFeatureKind;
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

struct Withdrawn {
    profile: ProfileRef,
    inferred: bool,
    slots: Vec<Vec<i64>>,
    losses: Vec<LossNote>,
}

/// The state that [`withdraw`] leaves of `profile`, whose group has `members`,
/// each with its record and its faces. A member of a second profile group holds
/// `beside`. The first two losses name `root`, the third the first member, and
/// the last another record.
fn withdrawn(marker: &str, members: &[(u32, &[i64])], profile: PlanarProfileRef) -> Withdrawn {
    withdrawn_under((GROUP, &[]), marker, members, &[], profile)
}

/// The state that [`withdraw`] leaves where the losses name `root` and the
/// transition gives the faces `unnamed` of member records.
fn withdrawn_under(
    (root, unnamed): (&str, &[(u32, i64)]),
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
    let unnamed = unnamed
        .iter()
        .map(|(record, face)| (member(*record), *face));
    withdraw(
        std::slice::from_mut(&mut extrusion),
        &mut operands,
        &groups,
        &FaceSources {
            lost: &lost_selection(STREAM, CACHED, marker),
            unnamed: &unnamed.collect::<UnnamedFaces>(),
        },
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
        note(own_name, root),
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
        assert_eq!(left.losses, losses(GROUP, &member(CACHED))[3..]);
    }
}

#[test]
fn the_other_members_of_the_group_keep_their_faces_and_the_loss_of_their_order() {
    let members: [(u32, &[i64]); 2] = [(CACHED, &[7]), (FOUND, &[8])];
    let left = withdrawn(USE_CACHE, &members, faces(&[7, 8], &[GROUP]));
    assert_eq!(left.profile, planar(native(GROUP)));
    assert_eq!(left.slots, [vec![], vec![8]]);
    let [order, _, _, other] = losses(GROUP, &member(CACHED)).try_into().unwrap();
    assert_eq!(left.losses, [order, other]);
}

#[test]
fn a_profile_that_the_transition_gives_stays() {
    let members: [(u32, &[i64]); 2] = [(CACHED, &[]), (FOUND, &[8])];
    let left = withdrawn(USE_CACHE, &members, faces(&[7, 8], &[GROUP]));
    assert_eq!(left.profile, planar(faces(&[7, 8], &[GROUP])));
    assert!(left.inferred);
    assert_eq!(left.losses, losses(GROUP, &member(CACHED)));
}

#[test]
fn a_cached_member_keeps_the_face_that_the_transition_gives() {
    let profile = || faces(&[7, 8], &[GROUP]);
    let members: [(u32, &[i64]); 2] = [(CACHED, &[7]), (FOUND, &[8])];
    let given = [(CACHED, 7), (FOUND, 8)];
    let left = withdrawn_under((GROUP, &given), USE_CACHE, &members, &[], profile());
    assert_eq!(left.profile, planar(profile()));
    assert!(left.inferred);
    assert_eq!(left.slots, [vec![7], vec![8]]);
    assert_eq!(left.losses, losses(GROUP, &member(CACHED)));

    let left = withdrawn_under((GROUP, &[(CACHED, 9)]), USE_CACHE, &members, &[], profile());
    assert_eq!(left.profile, planar(native(GROUP)));
    assert_eq!(left.slots, [vec![], vec![8]]);
}

#[test]
fn a_native_profile_keeps_the_loss_that_gives_its_reason() {
    let left = withdrawn(USE_CACHE, &[(CACHED, &[7])], native(GROUP));
    assert_eq!(left.profile, planar(native(GROUP)));
    assert_eq!(left.slots, [Vec::<i64>::new()]);
    let [reason, also, _, other] = losses(GROUP, &member(CACHED)).try_into().unwrap();
    assert_eq!(left.losses, [reason, also, other]);
}

#[test]
fn the_losses_of_the_root_group_go_with_the_faces_of_a_nested_group() {
    let root = &format!("{STREAM}:design-construction-operand-group#90");
    let members: [(u32, &[i64]); 1] = [(CACHED, &[7])];
    let left = withdrawn_under((root, &[]), USE_CACHE, &members, &[], faces(&[7], &[root]));
    assert_eq!(left.profile, planar(native(root)));
    assert_eq!(left.losses, losses(root, &member(CACHED))[3..]);
}

#[test]
fn a_profile_of_several_groups_becomes_the_profile_of_the_feature() {
    for (beside, first) in [(&[8][..], 0), (&[], 1)] {
        let left = withdrawn_under(
            (GROUP, &[]),
            USE_CACHE,
            &[(CACHED, &[7])],
            beside,
            faces(&[7, 8], &[GROUP, SECOND]),
        );
        assert_eq!(left.profile, planar(native(SCOPE)));
        let mut expected = losses(GROUP, &member(CACHED));
        expected.drain(1..3);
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
        assert_eq!(left.losses, losses(GROUP, &member(record)));
    }
}
