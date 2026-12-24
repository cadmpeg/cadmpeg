// SPDX-License-Identifier: Apache-2.0

use super::*;
use crate::records::feature::scope::{DesignExtrudeScope, DesignScopePayload};
use crate::records::topology::construction::DesignConstructionOperandRole;
use crate::records::topology::extrude_selection::DesignExtrudeFaceEncoding;
use crate::test_support::extrusion::{distance, group, parameter, prologue};

/// The travel of an extrusion with the extent, the parameters (in their
/// stored units) and the limit groups.
fn stated(
    prologue: DesignExtrudePrologue,
    parameters: &[(&str, &str, f64)],
    limits: &[(u32, DesignExtrudeFaceRole)],
) -> ExtrudeTravel {
    let scope = DesignParameterScope::empty(
        "f3d:Design/BulkStream.dat:scope#7",
        DesignScopePayload::Extrude(Some(DesignExtrudeScope {
            extrude_prologue: Some(prologue),
            ..DesignExtrudeScope::default()
        })),
        7,
    );
    let parameters = (30..)
        .zip(parameters)
        .map(|(record, (role, unit, value))| parameter(record, role, unit, *value))
        .collect::<Vec<_>>();
    let groups = limits
        .iter()
        .map(|(record, usage)| {
            let role = DesignConstructionOperandRole::ExtrudeFaces {
                encoding: DesignExtrudeFaceEncoding::Faces,
                usage: *usage,
            };
            group(7, *record, &[record + 1], role)
        })
        .collect::<Vec<_>>();
    read(
        &scope,
        groups.iter(),
        &parameters.iter().collect::<Vec<_>>(),
    )
    .unwrap()
}

fn to(extent: DesignExtrudeExtent) -> DesignExtrudePrologue {
    prologue(extent, DesignExtrudeStart::ProfilePlane)
}

/// Faces of the group at `record`, at `offset` from them.
fn faces(record: u32, offset: f64) -> TravelEnd {
    TravelEnd::Faces {
        group: format!("f3d:Design/BulkStream.dat:group#{record}"),
        offset,
    }
}

#[test]
fn the_sign_of_the_first_distance_is_the_side_of_the_travel() {
    for (stored, reversed) in [(0.5, false), (-0.5, true)] {
        let travel = stated(
            to(DesignExtrudeExtent::OneSidedDistance),
            &[("AlongDistance", "mm", stored)],
            &[],
        );
        assert_eq!(travel.reversed, Some(reversed));
        assert_eq!(travel.sides, TravelSides::One(distance(5.0)));
        assert_eq!(travel.start, TravelStart::ProfilePlane);
    }
}

#[test]
fn a_taper_drafts_its_own_side() {
    let travel = stated(
        to(DesignExtrudeExtent::TwoSidedDistance),
        &[
            ("AlongDistance", "mm", 0.3),
            ("AgainstDistance", "mm", 0.2),
            ("Side2TaperAngle", "deg", 0.1),
        ],
        &[],
    );
    let drafted = TravelEnd::Distance {
        length: 2.0,
        drafted: true,
    };
    assert_eq!(travel.sides, TravelSides::Two(distance(3.0), drafted));
}

#[test]
fn two_distances_of_opposite_sign_leave_one_side_between_them() {
    let travel = stated(
        to(DesignExtrudeExtent::TwoSidedDistance),
        &[
            ("AlongDistance", "mm", 0.5),
            ("AgainstDistance", "mm", -0.2),
        ],
        &[],
    );
    assert_eq!(travel.start, TravelStart::Offset(2.0));
    assert_eq!(travel.reversed, Some(false));
    assert_eq!(travel.sides, TravelSides::One(distance(3.0)));
}

#[test]
fn a_zero_first_side_takes_its_direction_from_the_second_side_sign() {
    for (against, reversed) in [(-0.4, false), (0.4, true)] {
        let travel = stated(
            to(DesignExtrudeExtent::TwoSidedDistance),
            &[
                ("AlongDistance", "mm", 0.0),
                ("AgainstDistance", "mm", against),
            ],
            &[],
        );
        assert_eq!(travel.reversed, Some(reversed));
        assert_eq!(travel.start, TravelStart::ProfilePlane);
        assert_eq!(travel.sides, TravelSides::One(distance(4.0)));
    }
}

#[test]
fn two_coincident_ends_state_no_length() {
    let travel = stated(
        to(DesignExtrudeExtent::TwoSidedDistance),
        &[
            ("AlongDistance", "mm", 0.44),
            ("AgainstDistance", "mm", -0.44),
        ],
        &[],
    );
    assert_eq!(travel.sides, TravelSides::One(TravelEnd::Unread));
}

#[test]
fn a_side_to_faces_names_their_group_and_its_offset() {
    let travel = stated(
        to(DesignExtrudeExtent::OneSidedToFace),
        &[("Side1Offset", "mm", -0.15)],
        &[(90, DesignExtrudeFaceRole::Termination)],
    );
    assert_eq!(travel.sides, TravelSides::One(faces(90, -1.5)));
    assert!(travel.sides.limited());
    let travel = stated(
        to(DesignExtrudeExtent::TwoSidedDistanceToFace),
        &[("AlongDistance", "mm", 0.5)],
        &[(90, DesignExtrudeFaceRole::Termination)],
    );
    let sides = TravelSides::Two(distance(5.0), faces(90, 0.0));
    assert!(sides.limited());
    assert_eq!(travel.sides, sides);
}

#[test]
fn a_side_with_no_group_or_no_distance_is_unread() {
    let to_face = stated(to(DesignExtrudeExtent::OneSidedToFace), &[], &[]);
    assert_eq!(to_face.sides, TravelSides::One(TravelEnd::Unread));
    let blind = stated(to(DesignExtrudeExtent::OneSidedDistance), &[], &[]);
    assert_eq!(blind.sides, TravelSides::One(TravelEnd::Unread));
    assert!(!blind.sides.limited());
}

#[test]
fn the_start_is_the_plane_an_offset_from_it_or_faces() {
    let form = DesignExtrudeExtent::OneSidedDistance;
    let start = |start, parameters: &[(&str, &str, f64)], limits: &[_]| {
        stated(prologue(form, start), parameters, limits).start
    };
    let along = ("AlongDistance", "mm", 0.5);
    let offset = ("ProfileOffset", "mm", 0.1);
    let selected = [(90, DesignExtrudeFaceRole::Start)];
    assert_eq!(
        start(
            DesignExtrudeStart::OffsetProfilePlane,
            &[along, offset],
            &[]
        ),
        TravelStart::Offset(1.0)
    );
    let TravelEnd::Faces { group, offset: at } = faces(90, 1.0) else {
        panic!("unexpected branch")
    };
    assert_eq!(
        start(DesignExtrudeStart::FromFace, &[along, offset], &selected),
        TravelStart::Faces { group, offset: at }
    );
    assert_eq!(
        start(DesignExtrudeStart::OffsetProfilePlane, &[along], &[]),
        TravelStart::Unread
    );
}

/// A group of bodies with the role of a target is no limit of an extrusion
/// that ends at none.
#[test]
fn an_extrusion_with_no_target_has_no_end_group() {
    let role = DesignConstructionOperandRole::Other(DesignOperandRole::ROLE_0X5);
    let bodies = group(7, 90, &[91], role);
    let ends = |extent| {
        let start = DesignExtrudeStart::ProfilePlane;
        LimitGroups::read(prologue(extent, start), std::iter::once(&bodies)).ends
    };
    assert_eq!(ends(DesignExtrudeExtent::OneSidedToFace), [&bodies]);
    assert!(ends(DesignExtrudeExtent::OneSidedThroughAll).is_empty());
}

/// A group of bodies beside the face group of an extent that ends at a face is
/// no second end.
#[test]
fn an_extrusion_through_all_to_a_face_ends_at_its_face_group() {
    let bodies = DesignConstructionOperandRole::Other(DesignOperandRole::ROLE_0X5);
    let faces = DesignConstructionOperandRole::ExtrudeFaces {
        encoding: DesignExtrudeFaceEncoding::Faces,
        usage: DesignExtrudeFaceRole::Termination,
    };
    let groups = [group(7, 90, &[91], faces), group(7, 95, &[96], bodies)];
    let extent = to(DesignExtrudeExtent::TwoSidedThroughAllToFace);
    let read = LimitGroups::read(extent, groups.iter());
    assert_eq!(read.end(), Some(&groups[0]));
}

/// The one group of bodies of a side that goes through all leaves a
/// selected-face start without its group.
#[test]
fn a_through_all_side_keeps_its_group_of_bodies_from_the_start() {
    let role = DesignConstructionOperandRole::Other(DesignOperandRole::ROLE_0X5);
    let bodies = group(7, 90, &[91], role);
    let absent = |start, groups: &[DesignConstructionOperandGroup]| {
        let form = prologue(DesignExtrudeExtent::OneSidedThroughAll, start);
        LimitGroups::read(form, groups.iter()).start_absent
    };
    let held = std::slice::from_ref(&bodies);
    assert!(absent(DesignExtrudeStart::FromFace, held));
    assert!(!absent(DesignExtrudeStart::FromFace, &[]));
    assert!(!absent(DesignExtrudeStart::ProfilePlane, held));
}

/// An Extrude in the scope 7 that starts at a face and goes through all, and
/// its `ProfileOffset`.
fn through_all_from_a_face() -> (DesignParameterScope, DesignParameter) {
    let scope = DesignParameterScope::empty(
        "f3d:Design/BulkStream.dat:scope#7",
        DesignScopePayload::Extrude(Some(DesignExtrudeScope {
            extrude_prologue: Some(prologue(
                DesignExtrudeExtent::OneSidedThroughAll,
                DesignExtrudeStart::FromFace,
            )),
            ..DesignExtrudeScope::default()
        })),
        7,
    );
    (scope, parameter(30, "ProfileOffset", "mm", 0.2))
}

fn start_faces() -> TravelStart {
    TravelStart::Faces {
        group: "f3d:Design/BulkStream.dat:group#90".to_owned(),
        offset: 2.0,
    }
}

/// A role-`0x11` group selects start faces, also in the seventh slot of a
/// through-all side.
#[test]
fn a_face_group_in_the_seventh_slot_of_a_through_all_side_is_the_start_group() {
    use crate::design::decode::operands::extrude_roles::assign_extrude_face_roles;

    let (scope, offset) = through_all_from_a_face();
    let role = DesignConstructionOperandRole::Other(DesignOperandRole::FACES);
    let mut groups = [group(7, 90, &[91], role)];
    assign_extrude_face_roles(&scope, &mut groups, Some(90));
    assert_eq!(
        groups[0].extrude_face_role(),
        Some(DesignExtrudeFaceRole::Start)
    );
    let travel = read(&scope, groups.iter(), &[&offset]).unwrap();
    assert_eq!(travel.start, start_faces());
}

/// A role-`5` group in the seventh slot of a through-all side is the start group
/// when a face recipe or an entity selection is a member of it.
#[test]
fn a_group_with_a_face_member_is_the_start_group_of_a_through_all_side() {
    use crate::design::decode::operands::extrude_roles::{
        assign_extrude_face_roles, restore_extrude_start_groups,
    };

    const OPERAND: &str = "f3d:Design/BulkStream.dat:operand#91";
    let (scope, offset) = through_all_from_a_face();
    for (operand, restored) in [
        (Some((OPERAND, 7, 90)), true),
        (Some((OPERAND, 7, 95)), false),
        (Some((OPERAND, 8, 90)), false),
        (Some(("f3d:Other/BulkStream.dat:operand#91", 7, 90)), false),
        (None, false),
    ] {
        let role = DesignConstructionOperandRole::Other(DesignOperandRole::ROLE_0X5);
        let mut groups = [group(7, 90, &[91], role)];
        assign_extrude_face_roles(&scope, &mut groups, Some(90));
        restore_extrude_start_groups(
            std::slice::from_ref(&scope),
            &mut groups,
            operand.into_iter(),
        );
        let travel = read(&scope, groups.iter(), &[&offset]).unwrap();
        let expected = if restored {
            start_faces()
        } else {
            TravelStart::Offset(2.0)
        };
        assert_eq!(travel.start, expected, "{operand:?}");
    }

    let mut groups = [
        group(
            7,
            90,
            &[91],
            DesignConstructionOperandRole::Other(DesignOperandRole::FACES),
        ),
        group(
            7,
            95,
            &[96],
            DesignConstructionOperandRole::Other(DesignOperandRole::ROLE_0X5),
        ),
    ];
    assign_extrude_face_roles(&scope, &mut groups, Some(95));
    restore_extrude_start_groups(
        std::slice::from_ref(&scope),
        &mut groups,
        std::iter::once((OPERAND, 7, 95)),
    );
    assert_eq!(
        groups
            .each_ref()
            .map(DesignConstructionOperandGroup::extrude_face_role),
        [
            Some(DesignExtrudeFaceRole::Start),
            Some(DesignExtrudeFaceRole::Termination)
        ]
    );
}

/// The group that the seventh reference slot of a through-all side names is no
/// start group, also where its members are not read as bodies.
#[test]
fn the_group_that_the_seventh_slot_names_is_the_group_of_a_through_all_side() {
    use crate::design::decode::operands::extrude_roles::assign_extrude_face_roles;

    let (scope, offset) = through_all_from_a_face();
    let form = scope.extrude_prologue().unwrap();
    for (slot, usage, start) in [
        (
            Some(90),
            DesignExtrudeFaceRole::Termination,
            TravelStart::Offset(2.0),
        ),
        (None, DesignExtrudeFaceRole::Start, start_faces()),
    ] {
        let role = DesignConstructionOperandRole::Other(DesignOperandRole::ROLE_0X5);
        let mut groups = [group(7, 90, &[91], role)];
        assign_extrude_face_roles(&scope, &mut groups, slot);
        assert_eq!(groups[0].extrude_face_role(), Some(usage));
        assert_eq!(
            LimitGroups::read(form, groups.iter()).start_absent,
            slot.is_some()
        );
        let travel = read(&scope, groups.iter(), &[&offset]).unwrap();
        assert_eq!(travel.start, start);
    }
}
