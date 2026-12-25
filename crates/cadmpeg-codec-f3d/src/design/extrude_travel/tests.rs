// SPDX-License-Identifier: Apache-2.0

use super::*;
use crate::records::feature::scope::{DesignExtrudeScope, DesignScopePayload};
use crate::records::topology::construction::DesignConstructionOperandRole;
use crate::records::topology::extrude_selection::DesignExtrudeFaceEncoding;
use crate::test_support::extrusion::{distance, group, parameter, prologue};
use cadmpeg_core::serde_erase::json;

fn scope(
    prologue: DesignExtrudePrologue,
    lanes: Option<DesignFixedExtrudeParameters>,
) -> DesignParameterScope {
    DesignParameterScope::empty(
        "f3d:Design/BulkStream.dat:scope#7",
        DesignScopePayload::Extrude(Some(DesignExtrudeScope {
            extrude_prologue: Some(prologue),
            fixed_extrude_parameters: lanes,
            ..DesignExtrudeScope::default()
        })),
        7,
    )
}

/// The travel of an extrusion with the extent, the parameters (in their
/// stored units) and the limit groups.
fn stated(
    prologue: DesignExtrudePrologue,
    parameters: &[(&str, &str, f64)],
    limits: &[(u32, DesignExtrudeFaceRole)],
) -> ExtrudeTravel {
    with_lanes(prologue, None, parameters, limits)
}

/// The travel of an extrusion that also stores numbers in fixed lanes.
fn with_lanes(
    prologue: DesignExtrudePrologue,
    lanes: Option<DesignFixedExtrudeParameters>,
    parameters: &[(&str, &str, f64)],
    limits: &[(u32, DesignExtrudeFaceRole)],
) -> ExtrudeTravel {
    let scope = scope(prologue, lanes);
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

/// The lanes of a first distance with `carrier` and of a second distance, in
/// their stored unit.
fn distances(carrier: &str, along: f64, against: f64) -> DesignFixedExtrudeParameters {
    let scalar = |value: f64, record: u32| cadmpeg_core::json!({ "value": value, "record_index": record, "value_offset": 0 });
    json::from_value(cadmpeg_core::json!({
        "along_distance": { "carrier": carrier, "scalar": scalar(along, 11) },
        "against_distance": scalar(against, 17)
    }))
    .unwrap()
}

fn to(extent: DesignExtrudeExtent) -> DesignExtrudePrologue {
    prologue(extent, DesignExtrudeStart::ProfilePlane)
}

/// Faces of the group at `record`, at `offset` from them.
fn faces(record: u32, offset: f64) -> TravelEnd {
    TravelEnd::Faces {
        group: format!("f3d:Design/BulkStream.dat:group#{record}"),
        offset: Some(offset),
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
    assert_eq!(
        start(DesignExtrudeStart::FromFace, &[along, offset], &selected),
        TravelStart::Faces {
            group: "f3d:Design/BulkStream.dat:group#90".into(),
            offset: 1.0
        }
    );
    assert_eq!(
        start(DesignExtrudeStart::OffsetProfilePlane, &[along], &[]),
        TravelStart::Unread
    );
}

/// A group that does not close before the end faces is the start group where
/// the profile and the bodies are read. It is else read as one of these, and
/// the start is an offset.
#[test]
fn a_start_group_that_does_not_close_states_no_start() {
    use DesignConstructionOperandRole::{ExtrudeBodiesA, ExtrudeBodiesB, ExtrudeProfile};
    use DesignExtrudeOperation::{Cut, NewBody};

    let end = DesignConstructionOperandRole::ExtrudeFaces {
        encoding: DesignExtrudeFaceEncoding::Faces,
        usage: DesignExtrudeFaceRole::Termination,
    };
    let offset = parameter(30, "ProfileOffset", "mm", 0.1);
    for (stored, others, unclosed, start) in [
        (NewBody, &[ExtrudeProfile][..], 91, TravelStart::Unread),
        (
            Cut,
            &[ExtrudeProfile, ExtrudeBodiesA][..],
            91,
            TravelStart::Unread,
        ),
        (
            Cut,
            &[ExtrudeProfile, ExtrudeBodiesB][..],
            91,
            TravelStart::Unread,
        ),
        (
            NewBody,
            &[ExtrudeProfile][..],
            101,
            TravelStart::Offset(1.0),
        ),
        (Cut, &[ExtrudeProfile][..], 91, TravelStart::Offset(1.0)),
        (Cut, &[ExtrudeBodiesA][..], 91, TravelStart::Offset(1.0)),
        (NewBody, &[][..], 91, TravelStart::Offset(1.0)),
    ] {
        let mut prologue = prologue(
            DesignExtrudeExtent::OneSidedToFace,
            DesignExtrudeStart::FromFace,
        );
        let DesignExtrudePrologue::ReferenceAware { operation, .. } = &mut prologue else {
            panic!("a reference-aware prologue")
        };
        *operation = stored;
        let mut scope = scope(prologue, None);
        scope
            .try_edit(|draft| {
                draft.reference_members =
                    crate::records::identity::ReferenceRun::unlocated((90..=102).collect());
                draft.layout_fixture_frame();
            })
            .unwrap();
        scope.unclosed_construction_operand_groups = vec![unclosed];
        let groups = std::iter::once(&end)
            .chain(others)
            .zip((95..).step_by(2))
            .map(|(role, record)| group(7, record, &[record + 1], *role))
            .collect::<Vec<_>>();
        let travel = read(&scope, groups.iter(), &[&offset]).unwrap();
        assert_eq!(travel.start, start, "{stored:?} {others:?} {unclosed}");
        assert_eq!(travel.sides, TravelSides::One(faces(95, 0.0)));
    }
}

/// A group of bodies with the role of a target is no limit of an extrusion
/// that ends at none.
#[test]
fn an_extrusion_with_no_target_has_no_end_group() {
    let role = DesignConstructionOperandRole::Other(DesignOperandRole::ROLE_0X5);
    let bodies = group(7, 90, &[91], role);
    let ends = |extent| {
        let scope = scope(to(extent), None);
        LimitGroups::read(&scope, to(extent), std::iter::once(&bodies)).ends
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
    let read = LimitGroups::read(&scope(extent, None), extent, groups.iter());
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
        LimitGroups::read(&scope(form, None), form, groups.iter()).start_absent
    };
    let held = std::slice::from_ref(&bodies);
    assert!(absent(DesignExtrudeStart::FromFace, held));
    assert!(!absent(DesignExtrudeStart::FromFace, &[]));
    assert!(!absent(DesignExtrudeStart::ProfilePlane, held));
}

/// A new body with a distance whose one group is its profile stores no start
/// group. Another group, a group that does not close, or another operation can
/// hold or lack the start group.
#[test]
fn a_new_body_whose_one_group_is_its_profile_starts_at_an_offset() {
    use DesignConstructionOperandRole::{ExtrudeProfile, Other};
    use DesignExtrudeOperation::{Join, NewBody};

    let profile = || group(7, 97, &[98], ExtrudeProfile);
    let bodies = group(7, 95, &[96], Other(DesignOperandRole::ROLE_0X5));
    let offset = parameter(30, "ProfileOffset", "mm", 0.1);
    for (operation, groups, unclosed, start) in [
        (
            NewBody,
            vec![profile()],
            Vec::new(),
            TravelStart::Offset(1.0),
        ),
        (NewBody, vec![profile()], vec![91], TravelStart::Unread),
        (
            NewBody,
            vec![profile(), bodies],
            Vec::new(),
            TravelStart::Unread,
        ),
        (NewBody, Vec::new(), Vec::new(), TravelStart::Unread),
        (Join, vec![profile()], Vec::new(), TravelStart::Unread),
    ] {
        let mut form = prologue(
            DesignExtrudeExtent::OneSidedDistance,
            DesignExtrudeStart::FromFace,
        );
        let DesignExtrudePrologue::ReferenceAware {
            operation: stored, ..
        } = &mut form
        else {
            panic!("reference-aware prologue");
        };
        *stored = operation;
        let mut scope = scope(form, None);
        scope.unclosed_construction_operand_groups = unclosed;
        let travel = read(&scope, groups.iter(), &[&offset]).unwrap();
        assert_eq!(travel.start, start, "{operation:?}");
    }
}

/// A group that does not close before the group of a side that goes through
/// all is the start group where the profile and the bodies are read.
#[test]
fn a_through_all_side_does_not_stand_for_an_unclosed_start_group() {
    use DesignConstructionOperandRole::{ExtrudeBodiesA, ExtrudeProfile, Other};
    let form = prologue(
        DesignExtrudeExtent::OneSidedThroughAll,
        DesignExtrudeStart::FromFace,
    );
    let groups = [
        group(7, 95, &[96], Other(DesignOperandRole::ROLE_0X5)),
        group(7, 97, &[98], ExtrudeProfile),
        group(7, 99, &[100], ExtrudeBodiesA),
    ];
    for (unclosed, absent) in [(91, false), (101, true)] {
        let mut scope = scope(form, None);
        scope
            .try_edit(|draft| {
                draft.reference_members =
                    crate::records::identity::ReferenceRun::unlocated((90..=102).collect());
                draft.layout_fixture_frame();
            })
            .unwrap();
        scope.unclosed_construction_operand_groups = vec![unclosed];
        let read = LimitGroups::read(&scope, form, groups.iter());
        assert_eq!(read.start_absent, absent, "{unclosed}");
    }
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
            LimitGroups::read(&scope, form, groups.iter()).start_absent,
            slot.is_some()
        );
        let travel = read(&scope, groups.iter(), &[&offset]).unwrap();
        assert_eq!(travel.start, start);
    }
}

#[test]
fn the_reach_is_the_start_offset_and_the_longer_side() {
    let travel = |start, sides| ExtrudeTravel {
        operation: DesignExtrudeOperation::Join,
        reversed: None,
        start,
        sides,
    };
    let drafted = TravelEnd::Distance {
        length: 9.0,
        drafted: true,
    };
    for (start, sides, reach) in [
        (
            TravelStart::ProfilePlane,
            TravelSides::One(distance(-4.0)),
            Some(4.0),
        ),
        (
            TravelStart::Offset(-2.0),
            TravelSides::Two(distance(4.0), drafted),
            Some(11.0),
        ),
        (
            TravelStart::ProfilePlane,
            TravelSides::Two(distance(4.0), TravelEnd::ThroughAll),
            None,
        ),
        (
            TravelStart::Unread,
            TravelSides::Symmetric(distance(4.0)),
            None,
        ),
    ] {
        assert_eq!(travel(start, sides).reach(), reach);
    }
}

/// A parameter and its fixed lane hold one number, so a pair that differs
/// states none.
#[test]
fn a_distance_that_disagrees_with_its_lane_is_unread() {
    let along = |stored| {
        with_lanes(
            to(DesignExtrudeExtent::TwoSidedDistance),
            Some(distances("fixed_scalar", 0.5, 0.2)),
            &[("AlongDistance", "mm", stored)],
            &[],
        )
    };
    let agrees = along(0.5);
    assert_eq!(agrees.sides, TravelSides::Two(distance(5.0), distance(2.0)));
    assert_ne!(along(0.6).sides, agrees.sides);
    assert_eq!(along(0.6).heights(), None);
}

/// Two parameters of one role state no number, and no number is not zero.
#[test]
fn an_end_whose_taper_is_unread_is_unread() {
    let along = ("AlongDistance", "mm", 0.5);
    let against = ("AgainstDistance", "mm", 0.2);
    let first = ("TaperAngle", "deg", 0.1);
    let second = ("Side2TaperAngle", "deg", 0.1);
    let one = stated(
        to(DesignExtrudeExtent::OneSidedDistance),
        &[along, first, first],
        &[],
    );
    assert_eq!(one.sides, TravelSides::One(TravelEnd::Unread));
    let two = stated(
        to(DesignExtrudeExtent::TwoSidedDistance),
        &[along, against, second, second],
        &[],
    );
    assert_eq!(
        two.sides,
        TravelSides::Two(distance(5.0), TravelEnd::Unread)
    );
}

#[test]
fn an_unread_target_offset_leaves_the_faces_of_the_end() {
    let offset = ("Side1Offset", "mm", 0.1);
    let travel = stated(
        to(DesignExtrudeExtent::OneSidedToFace),
        &[offset, offset],
        &[(90, DesignExtrudeFaceRole::Termination)],
    );
    let end = TravelEnd::Faces {
        group: "f3d:Design/BulkStream.dat:group#90".into(),
        offset: None,
    };
    assert_eq!(travel.sides, TravelSides::One(end));
}

#[test]
fn a_start_whose_offset_is_unread_is_unread() {
    let offset = ("ProfileOffset", "mm", 0.1);
    let parameters = [("AlongDistance", "mm", 0.5), offset, offset];
    for start in [
        DesignExtrudeStart::ProfilePlane,
        DesignExtrudeStart::OffsetProfilePlane,
    ] {
        let form = prologue(DesignExtrudeExtent::OneSidedDistance, start);
        assert_eq!(stated(form, &parameters, &[]).start, TravelStart::Unread);
    }
}

/// A distance construction stores a magnitude, and the prologue its side.
#[test]
fn two_distances_without_a_sign_run_on_the_stored_side() {
    for reversed in [false, true] {
        let mut prologue = to(DesignExtrudeExtent::TwoSidedDistance);
        let DesignExtrudePrologue::ReferenceAware {
            direction_reversed, ..
        } = &mut prologue
        else {
            panic!("reference-aware prologue");
        };
        *direction_reversed = reversed;
        let lanes = distances("distance_construction", 0.5, 0.2);
        let travel = with_lanes(prologue, Some(lanes), &[], &[]);
        assert_eq!(travel.reversed, Some(reversed));
        assert_eq!(travel.sides, TravelSides::Two(distance(5.0), distance(2.0)));
        let ends = if reversed { [-5.0, 2.0] } else { [5.0, -2.0] };
        assert_eq!(travel.heights(), Some(ends));
    }
}

#[test]
fn an_extrusion_with_one_of_two_distances_has_no_heights() {
    for role in ["AlongDistance", "AgainstDistance"] {
        let travel = stated(
            to(DesignExtrudeExtent::TwoSidedDistance),
            &[(role, "mm", 0.5)],
            &[],
        );
        assert_eq!(travel.heights(), None);
    }
}

#[test]
fn the_heights_are_the_two_ends_above_the_plane_of_the_profile() {
    let moved = prologue(
        DesignExtrudeExtent::OneSidedDistance,
        DesignExtrudeStart::OffsetProfilePlane,
    );
    for (along, heights) in [(0.5, [1.0, 6.0]), (-0.5, [1.0, -4.0])] {
        let parameters = [("AlongDistance", "mm", along), ("ProfileOffset", "mm", 0.1)];
        assert_eq!(stated(moved, &parameters, &[]).heights(), Some(heights));
    }
    let same_side = stated(
        to(DesignExtrudeExtent::TwoSidedDistance),
        &[
            ("AlongDistance", "mm", -0.2),
            ("AgainstDistance", "mm", 0.5),
        ],
        &[],
    );
    assert_eq!(same_side.heights(), Some([-2.0, -5.0]));
    let symmetric = prologue(
        DesignExtrudeExtent::SymmetricDistance,
        DesignExtrudeStart::OffsetProfilePlane,
    );
    let parameters = [("AlongDistance", "mm", 1.0), ("ProfileOffset", "mm", -0.3)];
    let middle = stated(symmetric, &parameters, &[]);
    assert_eq!(middle.heights(), Some([-8.0, 2.0]));
    let through = stated(to(DesignExtrudeExtent::OneSidedThroughAll), &[], &[]);
    assert_eq!(through.heights(), None);
    let drafted = stated(
        to(DesignExtrudeExtent::OneSidedDistance),
        &[("AlongDistance", "mm", 0.5), ("TaperAngle", "deg", 0.1)],
        &[],
    );
    assert_eq!(drafted.heights(), None);
}
