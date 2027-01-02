// SPDX-License-Identifier: Apache-2.0

use super::*;
use crate::test_support::extrusion::{distance, group, parameter, prologue, shifted_mut};
use cadmpeg_core::serde_erase::json;
use cadmpeg_f3d_native::records::feature::scope::{DesignExtrudeScope, DesignScopePayload};
use cadmpeg_f3d_native::records::topology::construction::DesignConstructionOperandRole;
use cadmpeg_f3d_native::records::topology::extrude_selection::DesignExtrudeFaceEncoding;

fn scope(
    prologue: DesignExtrudePrologue,
    lanes: Option<DesignFixedExtrudeParameters>,
) -> DesignParameterScope {
    DesignParameterScope::try_empty(
        "f3d:Design/BulkStream.dat:scope#7",
        DesignScopePayload::Extrude(Some(DesignExtrudeScope {
            extrude_prologue: Some(prologue),
            fixed_extrude_parameters: lanes,
            ..DesignExtrudeScope::default()
        })),
        7,
    )
    .unwrap()
}

fn stated(
    prologue: DesignExtrudePrologue,
    parameters: &[(&str, &str, f64)],
    limits: &[(u32, DesignExtrudeFaceRole)],
) -> ExtrudeTravel {
    with_lanes(prologue, None, parameters, limits)
}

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
fn a_through_all_side_and_a_distance_run_from_the_profile_plane_or_start_at_the_distance() {
    let both = || TravelSides::Two(TravelEnd::ThroughAll, distance(6.0));
    let one = || TravelSides::One(TravelEnd::ThroughAll);
    for (against, reversed, start, sides) in [
        (0.6, false, TravelStart::ProfilePlane, both()),
        (-0.6, true, TravelStart::ProfilePlane, both()),
        (-0.6, false, TravelStart::Offset(6.0), one()),
        (0.6, true, TravelStart::Offset(-6.0), one()),
        (0.0, false, TravelStart::ProfilePlane, one()),
    ] {
        let mut prologue = to(DesignExtrudeExtent::TwoSidedThroughAllDistance);
        let Some(common) = shifted_mut(&mut prologue) else {
            panic!("reference-aware prologue");
        };
        common.direction_reversed = reversed;
        let travel = stated(prologue, &[("AgainstDistance", "mm", against)], &[]);
        assert_eq!(travel.reversed, Some(reversed), "{against}");
        assert_eq!(travel.start, start, "{against} {reversed}");
        assert_eq!(travel.sides, sides, "{against} {reversed}");
    }
}

#[test]
fn a_distance_on_the_through_all_side_is_where_that_side_starts() {
    let form = || to(DesignExtrudeExtent::TwoSidedDistanceThroughAll);
    let ahead = stated(form(), &[("AlongDistance", "mm", 0.6)], &[]);
    assert_eq!(ahead.reversed, Some(false));
    assert_eq!(ahead.start, TravelStart::ProfilePlane);
    assert_eq!(
        ahead.sides,
        TravelSides::Two(distance(6.0), TravelEnd::ThroughAll)
    );
    let behind = stated(form(), &[("AlongDistance", "mm", -0.6)], &[]);
    assert_eq!(behind.reversed, Some(true));
    assert_eq!(behind.start, TravelStart::Offset(-6.0));
    assert_eq!(behind.sides, TravelSides::One(TravelEnd::ThroughAll));
}

#[test]
fn a_travel_between_two_ends_of_one_side_counts_from_the_offset_start() {
    use DesignExtrudeExtent as Extent;
    for (extent, role, value, start) in [
        (
            Extent::TwoSidedDistanceThroughAll,
            "AlongDistance",
            -0.6,
            -1.0,
        ),
        (
            Extent::TwoSidedThroughAllDistance,
            "AgainstDistance",
            -0.6,
            11.0,
        ),
    ] {
        let prologue = prologue(extent, DesignExtrudeStart::OffsetProfilePlane);
        let lengths = [(role, "mm", value), ("ProfileOffset", "mm", 0.5)];
        let travel = stated(prologue, &lengths, &[]);
        assert_eq!(travel.start, TravelStart::Offset(start), "{role}");
        assert_eq!(travel.sides, TravelSides::One(TravelEnd::ThroughAll));
    }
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
        let Some(common) = shifted_mut(&mut prologue) else {
            panic!("a reference-aware prologue")
        };
        common.operation = stored;
        let mut scope = scope(prologue, None);
        scope
            .try_edit(|draft| {
                draft.reference_members =
                    cadmpeg_f3d_native::records::identity::ReferenceRun::unlocated(
                        (90..=102).collect(),
                    );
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

#[test]
fn a_second_target_alone_ends_a_travel_against_the_first_side() {
    let usage = |usage| DesignConstructionOperandRole::ExtrudeFaces {
        encoding: DesignExtrudeFaceEncoding::Faces,
        usage,
    };
    let groups = [
        group(7, 90, &[91], usage(DesignExtrudeFaceRole::Start)),
        group(7, 95, &[96], usage(DesignExtrudeFaceRole::Termination)),
    ];
    let parameters = [
        parameter(30, "ProfileOffset", "mm", 0.2),
        parameter(31, "Side1Offset", "mm", 0.0),
        parameter(32, "Side2Offset", "mm", 0.3),
    ];
    let parameters = parameters.iter().collect::<Vec<_>>();
    let extents = [
        DesignExtrudeExtent::TwoSidedToFaces,
        DesignExtrudeExtent::TwoSidedToTargetsOptionZero,
        DesignExtrudeExtent::TwoSidedToTargetsOptionTwo,
    ];
    for (stored, extent) in [false, true]
        .into_iter()
        .flat_map(|stored| extents.map(|extent| (stored, extent)))
    {
        let mut form = prologue(extent, DesignExtrudeStart::FromFace);
        let Some(common) = shifted_mut(&mut form) else {
            panic!("reference-aware prologue");
        };
        common.direction_reversed = stored;
        let mut scope = scope(form, None);
        let travel = read(&scope, groups.iter(), &parameters).unwrap();
        assert_eq!(
            travel.sides,
            TravelSides::Two(TravelEnd::Unread, TravelEnd::Unread)
        );
        scope.extrude_mut().unwrap().extrude_first_target_absent = true;
        let travel = read(&scope, groups.iter(), &parameters).unwrap();
        assert_eq!(travel.start, start_faces());
        assert_eq!(travel.reversed, Some(!stored));
        assert_eq!(travel.sides, TravelSides::One(faces(95, 3.0)));
    }
}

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
        let Some(common) = shifted_mut(&mut form) else {
            panic!("reference-aware prologue");
        };
        common.operation = operation;
        let mut scope = scope(form, None);
        scope.unclosed_construction_operand_groups = unclosed;
        let travel = read(&scope, groups.iter(), &[&offset]).unwrap();
        assert_eq!(travel.start, start, "{operation:?}");
    }
}

#[test]
fn a_boolean_over_one_distance_with_only_profile_and_bodies_stores_no_start_group() {
    use DesignConstructionOperandRole::{ExtrudeBodiesA, ExtrudeProfile, Other};
    use DesignExtrudeOperation::{Cut, Intersect, Join, NewBody};

    let profile = || group(7, 97, &[98], ExtrudeProfile);
    let bodies = || group(7, 99, &[100], ExtrudeBodiesA);
    let faces = || group(7, 95, &[96], Other(DesignOperandRole::ROLE_0X5));
    let one = DesignExtrudeExtent::OneSidedDistance;
    let symmetric = DesignExtrudeExtent::SymmetricDistance;
    let two = DesignExtrudeExtent::TwoSidedDistance;
    for (extent, operation, groups, unclosed, absent) in [
        (one, Cut, vec![bodies(), profile()], vec![], true),
        (one, Join, vec![profile(), bodies()], vec![], true),
        (
            symmetric,
            Intersect,
            vec![bodies(), profile()],
            vec![],
            true,
        ),
        (symmetric, NewBody, vec![profile()], vec![], true),
        (one, NewBody, vec![profile(), bodies()], vec![], false),
        (one, Cut, vec![profile()], vec![], false),
        (one, Cut, vec![bodies()], vec![], false),
        (one, Cut, vec![bodies(), profile()], vec![91], false),
        (
            one,
            Cut,
            vec![bodies(), profile(), profile()],
            vec![],
            false,
        ),
        (one, Cut, vec![bodies(), profile(), faces()], vec![], false),
        (two, Cut, vec![bodies(), profile()], vec![], false),
    ] {
        let mut form = prologue(extent, DesignExtrudeStart::FromFace);
        let Some(common) = shifted_mut(&mut form) else {
            panic!("reference-aware prologue");
        };
        common.operation = operation;
        let mut scope = scope(form, None);
        scope.unclosed_construction_operand_groups = unclosed;
        let read = LimitGroups::read(&scope, form, groups.iter());
        assert_eq!(read.start_absent, absent, "{operation:?} {groups:?}");
    }
}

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
                    cadmpeg_f3d_native::records::identity::ReferenceRun::unlocated(
                        (90..=102).collect(),
                    );
                draft.layout_fixture_frame();
            })
            .unwrap();
        scope.unclosed_construction_operand_groups = vec![unclosed];
        let read = LimitGroups::read(&scope, form, groups.iter());
        assert_eq!(read.start_absent, absent, "{unclosed}");
    }
}

fn through_all_from_a_face() -> (DesignParameterScope, DesignParameter) {
    let scope = DesignParameterScope::try_empty(
        "f3d:Design/BulkStream.dat:scope#7",
        DesignScopePayload::Extrude(Some(DesignExtrudeScope {
            extrude_prologue: Some(prologue(
                DesignExtrudeExtent::OneSidedThroughAll,
                DesignExtrudeStart::FromFace,
            )),
            ..DesignExtrudeScope::default()
        })),
        7,
    )
    .unwrap();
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

#[test]
fn the_distance_between_the_ends_is_the_sum_of_two_sides() {
    let drafted = TravelEnd::Distance {
        length: 9.0,
        drafted: true,
    };
    for (sides, apart) in [
        (TravelSides::One(distance(-4.0)), Some(4.0)),
        (TravelSides::Symmetric(distance(4.0)), Some(4.0)),
        (TravelSides::Two(distance(4.0), drafted), Some(13.0)),
        (TravelSides::Two(distance(4.0), TravelEnd::ThroughAll), None),
        (TravelSides::Unread, None),
    ] {
        let travel = ExtrudeTravel {
            operation: DesignExtrudeOperation::Join,
            reversed: None,
            start: TravelStart::Unread,
            sides,
        };
        assert_eq!(travel.distance(), apart);
    }
}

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

#[test]
fn two_distances_without_a_sign_run_on_the_stored_side() {
    for reversed in [false, true] {
        let mut prologue = to(DesignExtrudeExtent::TwoSidedDistance);
        let Some(common) = shifted_mut(&mut prologue) else {
            panic!("reference-aware prologue");
        };
        common.direction_reversed = reversed;
        let lanes = distances("distance_construction", 0.5, 0.2);
        let travel = with_lanes(prologue, Some(lanes), &[], &[]);
        assert_eq!(travel.reversed, Some(reversed));
        assert_eq!(travel.sides, TravelSides::Two(distance(5.0), distance(2.0)));
        let ends = if reversed { [-5.0, 2.0] } else { [5.0, -2.0] };
        assert_eq!(travel.heights(), Some(ends));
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

#[test]
fn large_extrude_lane_binds_parameter_with_relative_tolerance() {
    let lanes = distances("fixed_scalar", 1.0e7, 1.0);
    let value_mm = 1.0e8_f64.next_up();
    let numbers = Numbers::read(Some(&lanes), |role, _| match role {
        "AlongDistance" => Held::Number(value_mm, 30u32),
        _ => Held::Absent,
    });
    assert!(numbers.unread.is_empty(), "{:?}", numbers.unread);
    assert_eq!(numbers.along.and_then(|stored| stored.parameter), Some(30));
}
