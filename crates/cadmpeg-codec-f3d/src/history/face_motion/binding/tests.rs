// SPDX-License-Identifier: Apache-2.0
use super::{
    consumed_among, group_selection, moved_face_selection, recipe_face_selection,
    selected_in_topologies, selection_among, FaceChanges, GroupFit,
};
use crate::history::face_motion::FaceMotion;
use cadmpeg_f3d_native::history_records::{
    AsmHistoricalCarrierBinding, AsmHistoricalCone, AsmHistoricalCylinder, AsmHistoricalPlane,
    AsmHistoricalTopology,
};
use cadmpeg_f3d_native::records::topology::face::DesignFaceOperand;
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::scalar::DirectionAboveEpsilon;
use cadmpeg_ir::scalar::Length;
use std::collections::BTreeSet;
const NORMAL_Z: Vector3 = Vector3 {
    x: 0.0,
    y: 0.0,
    z: 1.0,
};
const CYLINDER_ORIGIN: Point3 = Point3 {
    x: 4.0,
    y: 4.0,
    z: 0.0,
};
fn binding(entity: i64, carrier: i64) -> AsmHistoricalCarrierBinding {
    AsmHistoricalCarrierBinding { entity, carrier }
}
fn plane(surface: i64, z: f64) -> AsmHistoricalPlane {
    plane_at(surface, Point3::new(1.0, 2.0, z), NORMAL_Z)
}
fn plane_at(surface: i64, origin: Point3, normal: Vector3) -> AsmHistoricalPlane {
    AsmHistoricalPlane {
        surface,
        origin,
        normal,
    }
}
fn cylinder_at(surface: i64, origin: Point3, axis: Vector3, radius: f64) -> AsmHistoricalCylinder {
    AsmHistoricalCylinder {
        surface,
        origin,
        axis,
        radius,
    }
}
fn input() -> AsmHistoricalTopology {
    AsmHistoricalTopology {
        faces: vec![10, 20, 30].into(),
        face_surfaces: vec![binding(10, 100), binding(20, 200), binding(30, 300)].into(),
        surface_planes: vec![plane(100, 0.0), plane(200, 5.0)].into(),
        surface_cylinders: vec![cylinder_at(300, CYLINDER_ORIGIN, NORMAL_Z, 2.0)].into(),
        ..AsmHistoricalTopology::default()
    }
}
fn top_moves_up() -> AsmHistoricalTopology {
    let mut output = input();
    output.face_surfaces = vec![binding(10, 110), binding(20, 210), binding(30, 310)].into();
    output.surface_planes = vec![plane(110, 2.0), plane(210, 5.0)].into();
    output.surface_cylinders = vec![cylinder_at(310, CYLINDER_ORIGIN, NORMAL_Z, 2.0)].into();
    output
}
fn with_plane_10(origin: Point3, normal: Vector3) -> AsmHistoricalTopology {
    let mut output = top_moves_up();
    output.surface_planes[0] = plane_at(110, origin, normal);
    output
}
fn with_cylinder(row: AsmHistoricalCylinder) -> AsmHistoricalTopology {
    let mut output = top_moves_up();
    output.surface_cylinders[0] = row;
    output
}
fn offset(distance: f64) -> FaceMotion {
    FaceMotion::Offset {
        distance: Length::new(distance).unwrap(),
    }
}
fn translate(x: f64, y: f64, z: f64) -> FaceMotion {
    let shift = Vector3::new(x, y, z);
    FaceMotion::Translate {
        direction: DirectionAboveEpsilon::new(shift.unit().unwrap()).unwrap(),
        distance: Length::new(shift.norm()).unwrap(),
    }
}
fn select(
    members: &[u32],
    motion: &FaceMotion,
    updated: &[i64],
    output: &AsmHistoricalTopology,
) -> Option<Vec<i64>> {
    let updated: BTreeSet<i64> = updated.iter().copied().collect();
    moved_face_selection(members, motion, &updated, &input(), output)
}
#[test]
fn the_face_whose_plane_follows_an_offset_of_either_sign_is_the_selection() {
    for distance in [2.0, -2.0] {
        assert_eq!(
            select(&[1], &offset(distance), &[10, 20], &top_moves_up()),
            Some(vec![10])
        );
    }
}
#[test]
fn a_plane_row_that_moves_another_way_does_not_follow_the_motion() {
    for motion in [
        translate(0.0, 0.0, 3.0),
        translate(0.0, 2.0, 0.0),
        offset(3.0),
    ] {
        assert_eq!(select(&[1], &motion, &[10, 20], &top_moves_up()), None);
    }
}
#[test]
fn a_cylinder_follows_a_translation_with_its_radius() {
    let moved = |radius| {
        with_cylinder(cylinder_at(
            310,
            Point3::new(5.0, 4.0, 0.0),
            NORMAL_Z,
            radius,
        ))
    };
    assert_eq!(
        select(&[1], &translate(1.0, 0.0, 0.0), &[30], &moved(2.0)),
        Some(vec![30])
    );
    assert_eq!(
        select(&[1], &translate(1.0, 0.0, 0.0), &[30], &moved(3.0)),
        None
    );
    assert_eq!(
        select(&[1], &translate(2.0, 0.0, 0.0), &[30], &moved(2.0)),
        None
    );
}
#[test]
fn a_cylinder_follows_an_offset_on_its_axis_line() {
    let moved = |origin, radius| with_cylinder(cylinder_at(310, origin, NORMAL_Z, radius));
    let along_axis = Point3::new(4.0, 4.0, 9.0);
    for radius in [3.0, 1.0] {
        assert_eq!(
            select(&[1], &offset(1.0), &[30], &moved(along_axis, radius)),
            Some(vec![30])
        );
    }
    assert_eq!(
        select(&[1], &offset(2.0), &[30], &moved(along_axis, 3.0)),
        None
    );
    assert_eq!(
        select(
            &[1],
            &offset(1.0),
            &[30],
            &moved(Point3::new(5.0, 4.0, 0.0), 3.0)
        ),
        None
    );
}
#[test]
fn every_moved_face_counts_against_the_members() {
    let mut both = top_moves_up();
    both.surface_planes[1] = plane(210, 7.0);
    let motion = translate(0.0, 0.0, 2.0);
    assert_eq!(
        select(&[1, 2], &motion, &[10, 20], &both),
        Some(vec![10, 20])
    );
    assert_eq!(select(&[1], &motion, &[10, 20], &both), None);
    assert_eq!(select(&[1, 2, 3], &motion, &[10, 20], &both), None);
}
fn complete_motion(rows: [[f64; 4]; 3]) -> FaceMotion {
    FaceMotion::Transform {
        transform: cadmpeg_ir::transform::Transform::affine(rows).unwrap(),
    }
}
#[test]
fn complete_screw_motion_selects_transformed_plane_and_cylinder_rows() {
    let motion = complete_motion([[0., -1., 0., 2.], [1., 0., 0., -3.], [0., 0., 1., 0.25]]);
    let mut output = with_plane_10(Point3::new(0., -2., 0.25), NORMAL_Z);
    output.surface_cylinders[0] = cylinder_at(310, Point3::new(-2., 1., 0.25), NORMAL_Z, 2.);
    assert_eq!(
        select(&[1, 2], &motion, &[10, 20, 30], &output),
        Some(vec![10, 30])
    );
    for (origin, axis, radius) in [
        (Point3::new(-1., 1., 0.25), NORMAL_Z, 2.),
        (Point3::new(-2., 1., 0.25), Vector3::new(1., 0., 0.), 2.),
        (Point3::new(-2., 1., 0.25), NORMAL_Z, 3.),
    ] {
        output.surface_cylinders[0] = cylinder_at(310, origin, axis, radius);
        assert_eq!(select(&[1], &motion, &[30], &output), None);
    }
}
#[test]
fn a_fixed_or_unrepresentable_transformed_row_supplies_no_selection() {
    let mut fixed = input();
    fixed.surface_planes[0].origin = Point3::new(0., 0., 0.);
    let updated = [10].into_iter().collect();
    for rows in [
        [[1., 0., 0., 0.], [0., 1., 0., 0.], [0., 0., 1., 0.]],
        [[0., -1., 0., 0.], [1., 0., 0., 0.], [0., 0., 1., 0.]],
        [
            [1., 1.0e-14, 0., 0.],
            [-1.0e-14, 1., 0., 0.],
            [0., 0., 1., 0.],
        ],
    ] {
        assert_eq!(
            moved_face_selection(&[1], &complete_motion(rows), &updated, &fixed, &fixed),
            None
        );
    }
    let overflow = complete_motion([
        [f64::MAX, 0., 0., f64::MAX],
        [0., 1., 0., 0.],
        [0., 0., 1., 0.],
    ]);
    assert_eq!(select(&[1], &overflow, &[10], &input()), None);
}
fn member(record_index: u32, kind: &str, slots: &[i64]) -> DesignFaceOperand {
    let mut operand = crate::design::test_support::bounded_face_operand_with(
        &format!("f3d:test:face-operand#{record_index}"),
        5,
        6,
        record_index,
        0,
        "f3d:test:recipe#22",
        &cadmpeg_core::json!({
            "class_tag": "282", "paired_byte_offset": 12,
            "recipe_record_byte_offset": 24, "recipe_prefix_offset": 35,
            "recipe_kind": kind, "recipe_program": [0, -1, 3],
            "next_record_index": record_index + 2, "next_byte_offset": 36
        }),
    );
    operand.resolved_face_slots = slots.to_vec();
    operand
}
#[test]
fn a_cylinder_that_a_translation_along_its_axis_leaves_unchanged_completes_the_selection() {
    let motion = translate(0.0, 0.0, 2.0);
    let output = top_moves_up();
    assert_eq!(
        select(&[1, 2], &motion, &[10, 30], &output),
        Some(vec![10, 30])
    );
    assert_eq!(select(&[1], &motion, &[10, 30], &output), Some(vec![10]));
    assert_eq!(select(&[1, 2, 3], &motion, &[10, 30], &output), None);
}
fn cone_rows(surface: i64, apex_z: f64, half_angle: f64) -> AsmHistoricalCone {
    AsmHistoricalCone {
        surface,
        apex: Point3::new(1.0, 2.0, apex_z),
        axis: NORMAL_Z,
        half_angle,
    }
}
fn cone_input() -> AsmHistoricalTopology {
    AsmHistoricalTopology {
        faces: vec![10, 50].into(),
        face_surfaces: vec![binding(10, 100), binding(50, 500)].into(),
        surface_planes: vec![plane(100, 0.0)].into(),
        surface_cones: vec![cone_rows(500, -1.0, 0.5)].into(),
        ..AsmHistoricalTopology::default()
    }
}
#[test]
fn a_cone_follows_an_offset_by_the_distance_between_its_surfaces() {
    // The apex of a cone whose surface moves by 2 across itself.
    let follows = -1.0 + 2.0 / 0.5_f64.sin();
    let selected = |members: &[u32], distance: f64, after: &AsmHistoricalTopology| {
        let updated = [10, 50].into_iter().collect();
        moved_face_selection(members, &offset(distance), &updated, &cone_input(), after)
    };
    for distance in [2.0, -2.0] {
        // The cone keeps its surface, moves along its axis by 2, or opens.
        for after in [
            cone_output(-1.0, 0.5),
            cone_output(1.0, 0.5),
            cone_output(follows, 0.6),
        ] {
            assert_eq!(selected(&[1], distance, &after), Some(vec![10]));
            assert_eq!(selected(&[1, 2], distance, &after), None);
        }
        let after = cone_output(follows, 0.5);
        assert_eq!(selected(&[1, 2], distance, &after), Some(vec![10, 50]));
        // The offset moves each of the two faces, and the count names neither.
        assert_eq!(selected(&[1], distance, &after), None);
    }
    let mut aside = cone_output(follows, 0.5);
    aside.surface_cones[0].apex.x += 1.0;
    assert_eq!(selected(&[1, 2], 2.0, &aside), None);
}
fn cone_output(apex_z: f64, half_angle: f64) -> AsmHistoricalTopology {
    AsmHistoricalTopology {
        face_surfaces: vec![binding(10, 110), binding(50, 510)].into(),
        surface_planes: vec![plane(110, 2.0)].into(),
        surface_cones: vec![cone_rows(510, apex_z, half_angle)].into(),
        ..cone_input()
    }
}
/// Faces 10, 30, 50 and 60 of a plane, a cylinder and two cones, before and
/// after the plane and the cones rise by 2 along the axis of the cylinder.
fn stepped_shaft() -> (AsmHistoricalTopology, AsmHistoricalTopology) {
    let mut before = cone_input();
    before.faces = vec![10, 30, 50, 60].into();
    before.face_surfaces = vec![
        binding(10, 100),
        binding(30, 300),
        binding(50, 500),
        binding(60, 600),
    ]
    .into();
    before.surface_cylinders = vec![cylinder_at(300, CYLINDER_ORIGIN, NORMAL_Z, 2.0)].into();
    before.surface_cones = vec![cone_rows(500, -1.0, 0.5), cone_rows(600, -3.0, 0.5)].into();
    let mut after = cone_output(1.0, 0.5);
    after.faces = vec![10, 30, 50, 60].into();
    after.face_surfaces = vec![
        binding(10, 110),
        binding(30, 310),
        binding(50, 510),
        binding(60, 610),
    ]
    .into();
    after.surface_cylinders = vec![cylinder_at(310, CYLINDER_ORIGIN, NORMAL_Z, 2.0)].into();
    after.surface_cones = vec![cone_rows(510, 1.0, 0.5), cone_rows(610, -1.0, 0.5)].into();
    (before, after)
}
fn grouped(
    slots: &[i64],
    changes: &FaceChanges,
    before: &AsmHistoricalTopology,
    after: &AsmHistoricalTopology,
) -> [Option<Vec<i64>>; 2] {
    let members = (1..).take(slots.len()).collect::<Vec<u32>>();
    let operands = members
        .iter()
        .zip(slots)
        .map(|(&record, &slot)| member(record, "bounded_face", &[slot]))
        .collect::<Vec<_>>();
    let operands = operands.iter().collect::<Vec<_>>();
    let motion = translate(0.0, 0.0, 2.0);
    let fit = GroupFit::read(&members, &motion, changes, before, after);
    let recipes = recipe_face_selection(&members, &operands, before);
    [None, recipes].map(|recipes| group_selection(fit.as_ref(), recipes, || None))
}
#[test]
fn the_members_decide_between_a_moved_cone_and_an_unchanged_cylinder() {
    let (before, after) = stepped_shaft();
    let one_cone = changes(&[10, 30, 50], &[], &[]);
    let two_cones = changes(&[10, 30, 50, 60], &[], &[]);
    for (slots, changes) in [
        ([10, 30], &one_cone),
        ([10, 50], &one_cone),
        ([10, 30], &two_cones),
        ([10, 60], &two_cones),
    ] {
        let read = grouped(&slots, changes, &before, &after);
        assert_eq!(read, [None, Some(slots.to_vec())]);
    }
    assert_eq!(grouped(&[10, 60], &one_cone, &before, &after), [None, None]);
    let plane = grouped(&[10], &two_cones, &before, &after);
    assert_eq!(plane, [Some(vec![10]), Some(vec![10])]);
}
#[test]
fn a_moved_cone_or_a_resting_cylinder_that_is_stored_again_is_a_candidate_too() {
    let (before, mut after) = stepped_shaft();
    after.faces = vec![10, 30, 51].into();
    after.face_surfaces = vec![binding(10, 110), binding(30, 310), binding(51, 510)].into();
    let cone = changes(&[10, 30], &[50], &[51]);
    for slots in [[10, 30], [10, 50]] {
        let read = grouped(&slots, &cone, &before, &after);
        assert_eq!(read, [None, Some(slots.to_vec())]);
    }
    let plane = grouped(&[10], &cone, &before, &after);
    assert_eq!(plane, [Some(vec![10]), Some(vec![10])]);

    after.faces = vec![10, 31, 50].into();
    after.face_surfaces = vec![binding(10, 110), binding(31, 310), binding(50, 510)].into();
    let cylinder = changes(&[10, 50], &[30], &[31]);
    for slots in [[10, 30], [10, 50]] {
        let read = grouped(&slots, &cylinder, &before, &after);
        assert_eq!(read, [None, Some(slots.to_vec())]);
    }
}
#[test]
fn a_resting_cylinder_that_is_stored_again_completes_the_selection() {
    let (before, mut after) = stepped_shaft();
    after.faces = vec![10, 31].into();
    after.face_surfaces = vec![binding(10, 110), binding(31, 310)].into();
    let cylinder = changes(&[10], &[30], &[31]);
    assert_eq!(
        grouped(&[10, 30], &cylinder, &before, &after),
        [Some(vec![10, 30]), Some(vec![10, 30])]
    );
    assert_eq!(
        grouped(&[10], &cylinder, &before, &after),
        [Some(vec![10]), Some(vec![10])]
    );
}
#[test]
fn a_deleted_face_that_nothing_replaces_is_a_candidate_too() {
    let (before, mut after) = stepped_shaft();
    after.faces = vec![10, 30, 50].into();
    let beside_cylinder = changes(&[10, 30], &[60], &[]);
    assert_eq!(
        grouped(&[10, 60], &beside_cylinder, &before, &after),
        [Some(vec![10, 30]), Some(vec![10, 60])]
    );
    let beside_cone = changes(&[10, 50], &[60], &[]);
    for slots in [[10, 50], [10, 60]] {
        let read = grouped(&slots, &beside_cone, &before, &after);
        assert_eq!(read, [None, Some(slots.to_vec())]);
    }
}
#[test]
fn a_moved_cone_beside_more_deleted_faces_than_missing_members_leaves_the_selection_open() {
    let (before, mut after) = stepped_shaft();
    after.faces = vec![10, 50].into();
    let beside_two = changes(&[10, 50], &[30, 60], &[]);
    for slots in [[10, 30], [10, 50], [10, 60]] {
        let read = grouped(&slots, &beside_two, &before, &after);
        assert_eq!(read, [None, Some(slots.to_vec())]);
    }
}
#[test]
fn the_members_can_leave_out_a_moved_face_beside_a_moved_cone() {
    let (before, after) = tangent_shaft();
    let cone = changes(&[10, 50, 70], &[], &[]);
    for slots in [[10, 50], [50, 70], [10, 70]] {
        let read = grouped(&slots, &cone, &before, &after);
        assert_eq!(read, [Some(vec![10, 70]), Some(slots.to_vec())]);
    }
    let no_cone = changes(&[10, 30, 70], &[], &[]);
    assert_eq!(
        grouped(&[10, 30], &no_cone, &before, &after),
        [Some(vec![10, 70]), None]
    );
    let cylinder = changes(&[10, 30, 50], &[], &[]);
    assert_eq!(
        grouped(&[30], &cylinder, &before, &after),
        [Some(vec![10]), None]
    );
}
#[test]
fn candidates_that_number_the_missing_members_complete_the_selection() {
    let (before, after) = tangent_shaft();
    let few = changes(&[10, 30, 50], &[], &[]);
    assert_eq!(
        grouped(&[10, 30, 70], &few, &before, &after),
        [Some(vec![10, 30, 50]), None]
    );
    let four = [10, 30, 60, 70];
    assert_eq!(
        grouped(&four, &few, &before, &after),
        [None, Some(four.to_vec())]
    );
}
#[test]
fn a_group_whose_changed_faces_are_cones_selects_among_them() {
    let (before, after) = stepped_shaft();
    let cones = changes(&[50, 60], &[], &[]);
    assert_eq!(
        grouped(&[50, 60], &cones, &before, &after),
        [Some(vec![50, 60]), Some(vec![50, 60])]
    );
    assert_eq!(
        grouped(&[50], &cones, &before, &after),
        [None, Some(vec![50])]
    );
}
#[test]
fn moved_cones_that_number_the_missing_members_outweigh_fewer_unchanged_cylinders() {
    let (before, after) = stepped_shaft();
    let two_cones = changes(&[10, 30, 50, 60], &[], &[]);
    assert_eq!(
        grouped(&[10, 50, 60], &two_cones, &before, &after),
        [Some(vec![10, 50, 60]), Some(vec![10, 50, 60])]
    );
    assert_eq!(
        grouped(&[10, 30, 50], &two_cones, &before, &after),
        [Some(vec![10, 50, 60]), Some(vec![10, 30, 50])]
    );
}
#[test]
fn an_open_group_excludes_a_face_that_no_member_can_select() {
    let (before, after) = tangent_shaft();
    let motion = translate(0.0, 0.0, 2.0);
    let excluded = |members: &[u32], updated: &[i64]| {
        let changes = changes(updated, &[], &[]);
        let fit = GroupFit::read(members, &motion, &changes, &before, &after).unwrap();
        [10, 30, 50, 60, 70].map(|face| fit.excludes(face))
    };
    assert_eq!(
        excluded(&[1, 2], &[10, 30, 50]),
        [false, false, false, true, true]
    );
    assert_eq!(excluded(&[1, 2], &[10, 50]), [false; 5]);
    assert_eq!(excluded(&[1], &[10, 30, 50]), [false; 5]);
}

#[test]
fn an_offset_that_moves_no_face_consumes_the_one_face_that_it_deletes() {
    let before = input();
    let after = |faces: &[i64], lift: f64| {
        let mut state = input();
        state.faces.retain(|face| faces.contains(face));
        state.surface_planes[0] = plane(100, lift);
        state
    };
    let read = |motion: &FaceMotion, faces: &[i64], lift: f64, inserted: &[i64]| {
        let deleted = [10, 20, 30]
            .into_iter()
            .filter(|face| !faces.contains(face))
            .collect::<Vec<_>>();
        let changes = changes(&[10], &deleted, inserted);
        consumed_among(motion, &changes, &before, &after(faces, lift))
    };
    assert_eq!(read(&offset(2.0), &[10, 30], 0.0, &[]), Some(20));
    // Another motion, a second deleted face, a face that is moved, and a new
    // face.
    assert_eq!(read(&translate(0.0, 0.0, 2.0), &[10, 30], 0.0, &[]), None);
    assert_eq!(read(&offset(2.0), &[10], 0.0, &[]), None);
    assert_eq!(read(&offset(2.0), &[10, 30], 1.0, &[]), None);
    assert_eq!(read(&offset(2.0), &[10, 30], 0.0, &[40]), None);
}
/// [`stepped_shaft`] with a second plane, face 70, that rises with the first.
fn tangent_shaft() -> (AsmHistoricalTopology, AsmHistoricalTopology) {
    let (mut before, mut after) = stepped_shaft();
    for (state, surface, height) in [(&mut before, 700, 6.0), (&mut after, 710, 8.0)] {
        state.faces.push(70);
        state.face_surfaces.push(binding(70, surface));
        state.surface_planes.push(plane(surface, height));
    }
    (before, after)
}
fn changes(updated: &[i64], deleted: &[i64], inserted: &[i64]) -> FaceChanges {
    let set = |faces: &[i64]| faces.iter().copied().collect::<BTreeSet<i64>>();
    FaceChanges {
        updated: set(updated),
        deleted: set(deleted),
        inserted: set(inserted),
    }
}
fn rebuilt(lift: f64, keep_cone: bool) -> (AsmHistoricalTopology, AsmHistoricalTopology) {
    let before = AsmHistoricalTopology {
        faces: vec![10, 30, 50].into(),
        face_surfaces: vec![binding(10, 100), binding(30, 300), binding(50, 500)].into(),
        surface_planes: vec![plane(100, 5.0)].into(),
        surface_cylinders: vec![cylinder_at(300, Point3::new(4.0, 4.0, 0.0), NORMAL_Z, 2.0)].into(),
        surface_cones: vec![cone_rows(500, -1.0, 0.5)].into(),
        ..AsmHistoricalTopology::default()
    };
    let mut after = AsmHistoricalTopology {
        faces: vec![11, 31].into(),
        face_surfaces: vec![binding(11, 110), binding(31, 310)].into(),
        surface_planes: vec![plane(110, 5.0)].into(),
        surface_cylinders: vec![cylinder_at(310, Point3::new(4.0, 4.0, lift), NORMAL_Z, 2.0)]
            .into(),
        ..AsmHistoricalTopology::default()
    };
    if keep_cone {
        after.faces.push(51);
        after.face_surfaces.push(binding(51, 510));
        after.surface_cones = vec![cone_rows(510, -1.0, 0.5)].into();
    }
    (before, after)
}
#[test]
fn a_rebuilt_wall_that_follows_the_motion_is_the_selection_and_rebuilt_neighbours_are_not() {
    let (before, after) = rebuilt(2.0, true);
    assert_eq!(
        selection_among(
            &[1],
            &translate(0.0, 0.0, 2.0),
            &changes(&[], &[10, 30, 50], &[11, 31, 51]),
            &before,
            &after
        ),
        Some(vec![30])
    );
}
#[test]
fn a_rotated_side_face_is_the_selection() {
    let side = |surface, normal| AsmHistoricalTopology {
        faces: vec![10].into(),
        face_surfaces: vec![binding(10, surface)].into(),
        surface_planes: vec![plane_at(surface, Point3::new(0.0, 0.0, 0.0), normal)].into(),
        ..AsmHistoricalTopology::default()
    };
    let angle = 10.0_f64.to_radians();
    let rotation = FaceMotion::Rotate {
        axis_origin: cadmpeg_ir::scalar::FinitePoint3::new(Point3::new(0.0, 0.0, 0.0)).unwrap(),
        axis_dir: DirectionAboveEpsilon::from(cadmpeg_ir::scalar::UnitVector3::Z_AXIS),
        angle: cadmpeg_ir::scalar::Angle::new(angle).unwrap(),
    };
    let updated: BTreeSet<i64> = [10].into_iter().collect();
    let before = side(100, Vector3::new(0.0, -1.0, 0.0));
    let after = side(110, Vector3::new(angle.sin(), -angle.cos(), 0.0));
    assert_eq!(
        moved_face_selection(&[1], &rotation, &updated, &before, &after),
        Some(vec![10])
    );
    let unturned = side(110, Vector3::new(0.0, -1.0, 0.0));
    assert_eq!(
        moved_face_selection(&[1], &rotation, &updated, &before, &unturned),
        None
    );
}
#[test]
fn offset_selection_reads_held_topologies_without_materialized_history() {
    use cadmpeg_f3d_native::history_records::{
        AsmDeltaState, AsmHistoricalEntityDelta, AsmHistoricalRowsDelta,
        AsmHistoricalTopologyDelta, AsmHistoricalTransition, AsmHistory,
    };
    let state = |state_id, [previous_ref, next_ref]: [Option<i64>; 2], transition| AsmDeltaState {
        id: format!("f3d:test:state#{state_id}"),
        parent: "f3d:test:history#1".into(),
        byte_offset: 0,
        state_id,
        version_flag: 0,
        state_flag: 0,
        previous_ref,
        next_ref,
        node_index: state_id,
        partner_ref: None,
        owner_ref: 0,
        bulletin_boards: Vec::new(),
        records: Vec::new(),
        transition,
    };
    let transition = |previous_state_id, updated| AsmHistoricalTransition {
        geometry_unchanged: false,
        previous_state_id,
        records: AsmHistoricalEntityDelta::default(),
        topology: AsmHistoricalTopologyDelta {
            faces: AsmHistoricalEntityDelta {
                updated,
                ..Default::default()
            },
            ..Default::default()
        },
        record_revisions: Vec::new(),
        rows: AsmHistoricalRowsDelta::default(),
    };
    let history = AsmHistory::new(
        "f3d:test:history#1".into(),
        0,
        None,
        false,
        vec![
            state(1, [Some(2), None], Some(transition(None, Vec::new()))),
            state(2, [None, Some(1)], Some(transition(Some(1), vec![10]))),
        ],
    );
    let operand = member(21, "bounded_face", &[]);
    assert_eq!(
        selected_in_topologies(
            &[21],
            &FaceMotion::Offset {
                distance: Length::new(2.0).unwrap(),
            },
            &history,
            (&history.states()[1], &history.states()[0]),
            (&input(), &top_moves_up()),
            &[&operand],
        ),
        Some(vec![10])
    );
    assert_eq!(operand.record_index(), 21);
}

mod merged_pieces;

#[test]
fn a_translated_or_transformed_plane_with_tangential_origin_shift_still_follows() {
    let translated = with_plane_10(Point3::new(11.0, 2.0, 2.0), NORMAL_Z);
    assert_eq!(
        select(&[1], &translate(0.0, 0.0, 2.0), &[10, 20], &translated),
        Some(vec![10])
    );
    let screw = complete_motion([[0., -1., 0., 2.], [1., 0., 0., -3.], [0., 0., 1., 0.25]]);
    let transformed = with_plane_10(Point3::new(10.0, -4.0, 0.25), NORMAL_Z);
    assert_eq!(
        select(&[1], &screw, &[10, 20], &transformed),
        Some(vec![10])
    );
    let pure_tangential = with_plane_10(Point3::new(10.0, 2.0, 0.0), NORMAL_Z);
    assert_eq!(
        select(
            &[1],
            &translate(0.0, 0.0, 0.0001),
            &[10, 20],
            &pure_tangential
        ),
        None
    );
}
