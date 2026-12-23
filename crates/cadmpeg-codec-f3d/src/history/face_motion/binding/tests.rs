// SPDX-License-Identifier: Apache-2.0
use super::{
    agreed_selection, moved_face_selection, moved_faces, named_among, recipe_face_selection,
    selection_among, shared_surface_selection, FaceChanges,
};
use crate::history::face_motion::FaceMotion;
use crate::history_records::{
    AsmHistoricalCarrierBinding, AsmHistoricalCone, AsmHistoricalCylinder, AsmHistoricalPlane,
    AsmHistoricalTopology,
};
use crate::records::topology::face::DesignFaceOperand;
use cadmpeg_core::serde_erase::json;
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::scalar::Length;
use cadmpeg_ir::units::DirectionAboveEpsilon;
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

/// Faces 10 and 20 on planes at z = 0 and z = 5, and face 30 on a cylinder.
fn input() -> AsmHistoricalTopology {
    AsmHistoricalTopology {
        faces: vec![10, 20, 30],
        face_surfaces: vec![binding(10, 100), binding(20, 200), binding(30, 300)].into(),
        surface_planes: vec![plane(100, 0.0), plane(200, 5.0)].into(),
        surface_cylinders: vec![cylinder_at(300, CYLINDER_ORIGIN, NORMAL_Z, 2.0)].into(),
        ..AsmHistoricalTopology::default()
    }
}

/// The input with new carriers, where face 10 moves to z = 2.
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
fn the_face_whose_plane_follows_a_translation_is_the_selection() {
    assert_eq!(
        select(&[1], &translate(0.0, 0.0, 2.0), &[10, 20], &top_moves_up()),
        Some(vec![10])
    );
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
fn a_translation_within_the_plane_moves_the_row_origin() {
    let output = with_plane_10(Point3::new(4.0, 2.0, 0.0), NORMAL_Z);
    assert_eq!(
        select(&[1], &translate(3.0, 0.0, 0.0), &[10], &output),
        Some(vec![10])
    );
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
fn an_offset_shift_within_the_plane_does_not_follow_the_offset() {
    let output = with_plane_10(Point3::new(3.0, 2.0, 0.0), NORMAL_Z);
    assert_eq!(select(&[1], &offset(2.0), &[10], &output), None);
}

#[test]
fn a_turned_plane_does_not_follow_the_motion() {
    let output = with_plane_10(Point3::new(1.0, 2.0, 2.0), Vector3::new(0.0, 1.0, 0.0));
    assert_eq!(
        select(&[1], &translate(0.0, 0.0, 2.0), &[10], &output),
        None
    );
    assert_eq!(select(&[1], &offset(2.0), &[10], &output), None);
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
fn a_turned_cylinder_does_not_follow_a_translation() {
    let output = with_cylinder(cylinder_at(
        310,
        Point3::new(5.0, 4.0, 0.0),
        Vector3::new(1.0, 0.0, 0.0),
        2.0,
    ));
    assert_eq!(
        select(&[1], &translate(1.0, 0.0, 0.0), &[30], &output),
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
fn a_turned_cylinder_does_not_follow_an_offset() {
    let output = with_cylinder(cylinder_at(
        310,
        CYLINDER_ORIGIN,
        Vector3::new(1.0, 0.0, 0.0),
        3.0,
    ));
    assert_eq!(select(&[1], &offset(1.0), &[30], &output), None);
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

#[test]
fn a_face_that_no_transition_updates_does_not_count() {
    let mut both = top_moves_up();
    both.surface_planes[1] = plane(210, 7.0);
    assert_eq!(
        select(&[1], &translate(0.0, 0.0, 2.0), &[10], &both),
        Some(vec![10])
    );
}

#[test]
fn a_repeated_member_counts_once() {
    assert_eq!(
        select(
            &[1, 1],
            &translate(0.0, 0.0, 2.0),
            &[10, 20],
            &top_moves_up()
        ),
        Some(vec![10])
    );
}

#[test]
fn an_updated_face_without_a_row_in_the_input_states_no_selection() {
    let mut without = input();
    without.surface_planes.retain(|row| row.surface != 200);
    let updated: BTreeSet<i64> = [10, 20].into_iter().collect();
    assert_eq!(
        moved_face_selection(
            &[1],
            &translate(0.0, 0.0, 2.0),
            &updated,
            &without,
            &top_moves_up()
        ),
        None
    );
}

#[test]
fn an_updated_face_without_a_row_in_the_output_states_no_selection() {
    let mut output = top_moves_up();
    output.surface_planes.retain(|row| row.surface != 210);
    assert_eq!(
        select(&[1], &translate(0.0, 0.0, 2.0), &[10, 20], &output),
        None
    );
}

#[test]
fn an_updated_face_outside_either_state_states_no_selection() {
    assert_eq!(
        select(&[1], &translate(0.0, 0.0, 2.0), &[10, 99], &top_moves_up()),
        None
    );
    let mut output = top_moves_up();
    output.face_surfaces.retain(|row| row.entity != 20);
    assert_eq!(
        select(&[1], &translate(0.0, 0.0, 2.0), &[10, 20], &output),
        None
    );
}

#[test]
fn a_slot_with_two_rows_states_no_selection() {
    let mut output = top_moves_up();
    output.surface_planes.push(plane(210, 6.0));
    assert_eq!(
        select(&[1], &translate(0.0, 0.0, 2.0), &[10, 20], &output),
        None
    );
    let mut output = top_moves_up();
    output.face_surfaces.push(binding(20, 110));
    assert_eq!(
        select(&[1], &translate(0.0, 0.0, 2.0), &[10, 20], &output),
        None
    );
}

#[test]
fn a_surface_with_a_plane_and_a_cylinder_row_states_no_selection() {
    let mut output = top_moves_up();
    output
        .surface_cylinders
        .push(cylinder_at(210, CYLINDER_ORIGIN, NORMAL_Z, 1.0));
    assert_eq!(
        select(&[1], &translate(0.0, 0.0, 2.0), &[10, 20], &output),
        None
    );
}

#[test]
fn no_moved_face_states_no_selection() {
    assert_eq!(
        select(&[], &translate(0.0, 0.0, 2.0), &[20], &top_moves_up()),
        None
    );
}

#[test]
fn a_zero_offset_states_no_selection() {
    assert_eq!(select(&[1], &offset(0.0), &[20], &top_moves_up()), None);
}

#[test]
fn a_rotation_states_no_selection() {
    let rotation = FaceMotion::Rotate {
        axis_origin: cadmpeg_ir::units::FinitePoint3::new(Point3::new(0.0, 0.0, 0.0)).unwrap(),
        axis_dir: DirectionAboveEpsilon::from(cadmpeg_ir::units::UnitVector3::Z_AXIS),
        angle: cadmpeg_ir::scalar::Angle::new(1.0).unwrap(),
    };
    assert_eq!(select(&[1], &rotation, &[10, 20], &top_moves_up()), None);
}

fn complete_motion(rows: [[f64; 4]; 3]) -> FaceMotion {
    FaceMotion::Transform {
        transform: cadmpeg_ir::transform::Transform::affine(rows).unwrap(),
    }
}

#[test]
fn complete_motion_keeps_translation_selections_with_tiny_linear_components() {
    let motion = complete_motion([
        [1., 1.0e-14, 0., 3.],
        [-1.0e-14, 1., 0., 0.],
        [0., 0., 1., 0.],
    ]);
    let output = with_plane_10(Point3::new(4., 2., 0.), NORMAL_Z);
    assert_eq!(select(&[1], &motion, &[10, 20], &output), Some(vec![10]));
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
fn complete_rotation_maps_plane_normals_and_cylinder_axes() {
    let motion = complete_motion([[1., 0., 0., 0.], [0., 0., -1., 0.], [0., 1., 0., 0.]]);
    let direction = Vector3::new(0., -1., 0.);
    let mut output = with_plane_10(Point3::new(1., 0., 2.), direction);
    output.surface_cylinders[0] = cylinder_at(310, Point3::new(4., 0., 4.), direction, 2.);
    assert_eq!(
        select(&[1, 2], &motion, &[10, 30], &output),
        Some(vec![10, 30])
    );
    output.surface_planes[0].normal = NORMAL_Z;
    assert_eq!(select(&[1], &motion, &[10], &output), None);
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

#[test]
fn a_plane_row_that_moves_against_its_normal_follows_an_offset() {
    let output = with_plane_10(Point3::new(1.0, 2.0, -2.0), NORMAL_Z);
    for distance in [2.0, -2.0] {
        assert_eq!(
            select(&[1], &offset(distance), &[10], &output),
            Some(vec![10])
        );
    }
}

fn member(record_index: u32, kind: &str, slots: &[i64]) -> DesignFaceOperand {
    let mut operand: DesignFaceOperand = json::from_value(cadmpeg_core::json!({
        "id": format!("f3d:test:face-operand#{record_index}"), "scope_record_index": 5,
        "scope_reference_ordinal": 1, "group_record_index": 6, "group_member_ordinal": 0,
        "record_index": record_index, "byte_offset": 0, "class_tag": "282",
        "paired_byte_offset": 12, "paired_class_tag": "259",
        "recipe_record_index": record_index + 3, "recipe_record_byte_offset": 24,
        "recipe_id": "f3d:test:recipe#22", "recipe_prefix_offset": 35, "recipe_prefix_bytes": "",
        "recipe_references": [], "recipe_kind": kind, "recipe_program_offset": 0,
        "recipe_program": [0, -1, 3], "recipe_node_offsets": [], "recipe_nodes": [],
        "next_record_index": record_index + 2, "next_byte_offset": 36
    }))
    .unwrap();
    operand.resolved_face_slots = slots.to_vec();
    operand
}

fn select_by_recipes(members: &[u32], operands: &[DesignFaceOperand]) -> Option<Vec<i64>> {
    let operands: Vec<_> = operands.iter().collect();
    recipe_face_selection(members, &operands, &input())
}

#[test]
fn each_member_recipe_selects_one_distinct_input_face() {
    let operands = [
        member(1, "bounded_face", &[20]),
        member(2, "bounded_face", &[10]),
    ];
    assert_eq!(select_by_recipes(&[1, 2], &operands), Some(vec![10, 20]));
    assert_eq!(select_by_recipes(&[2, 1], &operands), Some(vec![10, 20]));
    assert_eq!(select_by_recipes(&[1, 1], &operands), Some(vec![20]));
}

#[test]
fn a_member_recipe_without_one_input_face_states_no_selection() {
    let resolved = member(1, "bounded_face", &[10]);
    for operands in [
        vec![resolved.clone()],
        vec![resolved.clone(), member(2, "bounded_face", &[])],
        vec![resolved.clone(), member(2, "bounded_face", &[20, 30])],
        vec![resolved.clone(), member(2, "bounded_face", &[99])],
        vec![resolved.clone(), member(2, "bounded_face", &[10])],
        vec![resolved.clone(), member(2, "face", &[20])],
        vec![
            resolved.clone(),
            member(2, "bounded_face", &[20]),
            member(2, "bounded_face", &[20]),
        ],
    ] {
        assert_eq!(select_by_recipes(&[1, 2], &operands), None);
    }
    assert_eq!(select_by_recipes(&[], &[resolved]), None);
}

#[test]
fn the_transitions_and_the_member_recipes_agree_or_state_no_selection() {
    assert_eq!(
        agreed_selection(Some(vec![10]), Some(vec![10])),
        Some(vec![10])
    );
    assert_eq!(agreed_selection(Some(vec![10]), Some(vec![20])), None);
    assert_eq!(agreed_selection(Some(vec![10]), None), Some(vec![10]));
    assert_eq!(agreed_selection(None, Some(vec![20])), Some(vec![20]));
    assert_eq!(agreed_selection(None, None), None);
}

/// The faces that members 21 and 22 name in a tetrahedron where the
/// transitions update `updated`. The recipe of member 21 names face 100 and
/// binds no complete boundary; the recipe of member 22 selects `held`.
fn select_named(members: &[u32], updated: &[i64], held: &[i64]) -> Option<Vec<i64>> {
    use crate::test_support::history::{changed_boundary_operand, tetrahedron_topology};
    let named = changed_boundary_operand();
    let resolved = member(22, "bounded_face", held);
    let changes = FaceChanges::updated(&updated.iter().copied().collect());
    named_among(
        members,
        &changes,
        &tetrahedron_topology(),
        &[&named, &resolved],
    )
}

#[test]
fn a_member_of_a_changed_boundary_selects_the_changed_face_that_it_names() {
    assert_eq!(select_named(&[21], &[100], &[101]), Some(vec![100]));
    assert_eq!(
        select_named(&[22, 21, 21], &[100, 101], &[101]),
        Some(vec![100, 101])
    );
}

#[test]
fn the_named_faces_of_a_group_are_distinct_changed_and_complete() {
    assert_eq!(select_named(&[21], &[101], &[101]), None);
    assert_eq!(select_named(&[21, 22], &[100], &[100]), None);
    assert_eq!(select_named(&[21, 22], &[100, 101], &[]), None);
    assert_eq!(select_named(&[21, 23], &[100, 101], &[101]), None);
    assert_eq!(select_named(&[22], &[101], &[101]), None);
}

/// Faces 40 and 41 on one cylinder and face 42 on a second cylinder of the
/// same axis and radius; the output offsets every one of them.
fn split_cylinder() -> (AsmHistoricalTopology, AsmHistoricalTopology) {
    let input = AsmHistoricalTopology {
        faces: vec![40, 41, 42],
        face_surfaces: vec![binding(40, 400), binding(41, 400), binding(42, 401)].into(),
        surface_cylinders: vec![
            cylinder_at(400, CYLINDER_ORIGIN, NORMAL_Z, 2.0),
            cylinder_at(401, CYLINDER_ORIGIN, NORMAL_Z, 2.0),
        ]
        .into(),
        ..AsmHistoricalTopology::default()
    };
    let output = AsmHistoricalTopology {
        faces: vec![40, 41, 42],
        face_surfaces: vec![binding(40, 410), binding(41, 411), binding(42, 412)].into(),
        surface_cylinders: vec![
            cylinder_at(410, CYLINDER_ORIGIN, NORMAL_Z, 1.5),
            cylinder_at(411, CYLINDER_ORIGIN, NORMAL_Z, 1.5),
            cylinder_at(412, CYLINDER_ORIGIN, NORMAL_Z, 1.5),
        ]
        .into(),
        ..AsmHistoricalTopology::default()
    };
    (input, output)
}

fn naming(record_index: u32, faces: &[i64]) -> DesignFaceOperand {
    let mut operand = member(record_index, "bounded_face", &[]);
    operand.recipe_references = vec![crate::records::dimensions::DesignRecipeReference {
        selector: 1,
        selector_offset: 0,
        token: "5".into(),
        token_integer: 0,
        token_offset: 0,
        design_reference: 7,
        design_reference_offset: 0,
        candidate_faces: faces
            .iter()
            .map(|face| crate::ids::brep_face_id(*face))
            .collect(),
        candidate_edges: Vec::new(),
        alternate_selector_faces: Vec::new(),
        alternate_selector_edges: Vec::new(),
        operand_offset: None,
    }];
    operand
}

fn select_shared(members: &[u32], updated: &[i64], named: &[i64]) -> Option<Vec<i64>> {
    let (input, output) = split_cylinder();
    let updated: BTreeSet<i64> = updated.iter().copied().collect();
    let moved = moved_faces(&offset(0.5), &updated, &input, &output)?;
    let operand = naming(1, named);
    shared_surface_selection(members, &moved, &[&operand], &input)
}

#[test]
fn every_moved_face_of_one_named_surface_is_the_selection_of_one_member() {
    assert_eq!(
        select_shared(&[1], &[40, 41], &[40, 41]),
        Some(vec![40, 41])
    );
    assert_eq!(
        select_shared(&[1, 1], &[40, 41], &[41, 40]),
        Some(vec![40, 41])
    );
}

#[test]
fn a_shared_surface_needs_a_reference_that_names_exactly_the_moved_faces() {
    assert_eq!(select_shared(&[1], &[40, 41], &[40]), None);
    assert_eq!(select_shared(&[1], &[40, 41], &[40, 41, 42]), None);
    assert_eq!(select_shared(&[1], &[40], &[40]), None);
}

#[test]
fn moved_faces_of_two_surfaces_or_two_members_state_no_shared_selection() {
    assert_eq!(select_shared(&[1], &[40, 41, 42], &[40, 41, 42]), None);
    assert_eq!(select_shared(&[1, 2], &[40, 41], &[40, 41]), None);
}

#[test]
fn a_member_recipe_selection_takes_precedence_over_the_shared_surface_reading() {
    let shared = || Some(vec![40, 41]);
    assert_eq!(
        super::group_selection(None, Some(vec![40]), shared),
        Some(vec![40])
    );
    assert_eq!(
        super::group_selection(None, None, shared),
        Some(vec![40, 41])
    );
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

#[test]
fn an_unchanged_cylinder_does_not_complete_a_selection_for_other_motions() {
    let output = with_plane_10(Point3::new(2.0, 2.0, 0.0), NORMAL_Z);
    assert_eq!(
        select(&[1, 2], &translate(1.0, 0.0, 0.0), &[10, 30], &output),
        None
    );
    let mut wider = top_moves_up();
    wider.surface_cylinders[0] = cylinder_at(310, CYLINDER_ORIGIN, NORMAL_Z, 3.0);
    assert_eq!(
        select(&[1, 2], &translate(0.0, 0.0, 2.0), &[10, 30], &wider),
        None
    );
}

#[test]
fn a_cylinder_alone_does_not_form_a_selection_by_staying() {
    let output = top_moves_up();
    assert_eq!(
        select(&[1, 2], &translate(0.0, 0.0, 2.0), &[20, 30], &output),
        None
    );
}

fn cone_rows(surface: i64, apex_z: f64, half_angle: f64) -> AsmHistoricalCone {
    AsmHistoricalCone {
        surface,
        apex: Point3::new(1.0, 2.0, apex_z),
        axis: NORMAL_Z,
        half_angle,
    }
}

/// Faces 10 and 50: a plane at z = 0 and a cone with its apex at z = -1.
fn cone_input() -> AsmHistoricalTopology {
    AsmHistoricalTopology {
        faces: vec![10, 50],
        face_surfaces: vec![binding(10, 100), binding(50, 500)].into(),
        surface_planes: vec![plane(100, 0.0)].into(),
        surface_cones: vec![cone_rows(500, -1.0, 0.5)].into(),
        ..AsmHistoricalTopology::default()
    }
}

fn cone_output(apex_z: f64, half_angle: f64) -> AsmHistoricalTopology {
    AsmHistoricalTopology {
        face_surfaces: vec![binding(10, 110), binding(50, 510)].into(),
        surface_planes: vec![plane(110, 2.0)].into(),
        surface_cones: vec![cone_rows(510, apex_z, half_angle)].into(),
        ..cone_input()
    }
}

fn select_cone(
    members: &[u32],
    motion: &FaceMotion,
    output: &AsmHistoricalTopology,
) -> Option<Vec<i64>> {
    let updated: BTreeSet<i64> = [10, 50].into_iter().collect();
    moved_face_selection(members, motion, &updated, &cone_input(), output)
}

#[test]
fn a_cone_row_whose_apex_follows_a_translation_is_carried_by_the_selected_face() {
    let motion = translate(0.0, 0.0, 2.0);
    let output = cone_output(1.0, 0.5);
    assert_eq!(select_cone(&[1], &motion, &output), Some(vec![10]));
    assert_eq!(select_cone(&[1, 2], &motion, &output), Some(vec![10, 50]));
}

#[test]
fn a_cone_row_that_stays_or_opens_differently_does_not_follow() {
    let motion = translate(0.0, 0.0, 2.0);
    assert_eq!(
        select_cone(&[1], &motion, &cone_output(-1.0, 0.5)),
        Some(vec![10])
    );
    assert_eq!(
        select_cone(&[1], &motion, &cone_output(1.0, 0.75)),
        Some(vec![10])
    );
}

#[test]
fn a_cone_row_states_no_selection_for_an_offset() {
    assert_eq!(
        select_cone(&[1], &offset(2.0), &cone_output(1.0, 0.5)),
        None
    );
}

#[test]
fn a_cone_and_an_unchanged_cylinder_leave_the_plane_and_the_cylinder_selected() {
    let mut before = cone_input();
    before.faces.push(30);
    before.face_surfaces.push(binding(30, 300));
    before.surface_cylinders = vec![cylinder_at(300, CYLINDER_ORIGIN, NORMAL_Z, 2.0)].into();
    let mut after = cone_output(1.0, 0.5);
    after.faces.push(30);
    after.face_surfaces.push(binding(30, 310));
    after.surface_cylinders = vec![cylinder_at(310, CYLINDER_ORIGIN, NORMAL_Z, 2.0)].into();
    let updated: BTreeSet<i64> = [10, 30, 50].into_iter().collect();
    let motion = translate(0.0, 0.0, 2.0);
    assert_eq!(
        moved_face_selection(&[1, 2], &motion, &updated, &before, &after),
        Some(vec![10, 30])
    );
    assert_eq!(
        moved_face_selection(&[1, 2, 3], &motion, &updated, &before, &after),
        None
    );
}

fn changes(updated: &[i64], deleted: &[i64], inserted: &[i64]) -> FaceChanges {
    let set = |faces: &[i64]| faces.iter().copied().collect::<BTreeSet<i64>>();
    FaceChanges {
        updated: set(updated),
        deleted: set(deleted),
        inserted: set(inserted),
    }
}

/// A hole wall, a chamfer cone and a top plane that the save rebuilds with
/// new identities: the wall moves by `lift`, the cone and the plane stay
/// unless `cone_apex` moves the cone.
fn rebuilt(lift: f64, keep_cone: bool) -> (AsmHistoricalTopology, AsmHistoricalTopology) {
    let before = AsmHistoricalTopology {
        faces: vec![10, 30, 50],
        face_surfaces: vec![binding(10, 100), binding(30, 300), binding(50, 500)].into(),
        surface_planes: vec![plane(100, 5.0)].into(),
        surface_cylinders: vec![cylinder_at(300, Point3::new(4.0, 4.0, 0.0), NORMAL_Z, 2.0)].into(),
        surface_cones: vec![cone_rows(500, -1.0, 0.5)].into(),
        ..AsmHistoricalTopology::default()
    };
    let mut after = AsmHistoricalTopology {
        faces: vec![11, 31],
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
fn a_selected_face_that_nothing_replaces_completes_the_selection() {
    let (before, after) = rebuilt(2.0, false);
    let motion = translate(0.0, 0.0, 2.0);
    let all = changes(&[], &[10, 30, 50], &[11, 31]);
    assert_eq!(
        selection_among(&[1, 2], &motion, &all, &before, &after),
        Some(vec![30, 50])
    );
    assert_eq!(
        selection_among(&[1, 2, 3], &motion, &all, &before, &after),
        None
    );
}

#[test]
fn a_deleted_face_without_a_row_states_no_selection() {
    let (mut before, after) = rebuilt(2.0, true);
    before.surface_cones.clear();
    assert_eq!(
        selection_among(
            &[1],
            &translate(0.0, 0.0, 2.0),
            &changes(&[], &[10, 30, 50], &[11, 31, 51]),
            &before,
            &after
        ),
        None
    );
}

#[test]
fn a_rotated_side_face_is_the_selection() {
    let side = |surface, normal| AsmHistoricalTopology {
        faces: vec![10],
        face_surfaces: vec![binding(10, surface)].into(),
        surface_planes: vec![plane_at(surface, Point3::new(0.0, 0.0, 0.0), normal)].into(),
        ..AsmHistoricalTopology::default()
    };
    let angle = 10.0_f64.to_radians();
    let rotation = FaceMotion::Rotate {
        axis_origin: cadmpeg_ir::units::FinitePoint3::new(Point3::new(0.0, 0.0, 0.0)).unwrap(),
        axis_dir: DirectionAboveEpsilon::from(cadmpeg_ir::units::UnitVector3::Z_AXIS),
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
    use crate::history_records::{
        AsmDeltaState, AsmHistoricalEntityDelta, AsmHistoricalRowsDelta,
        AsmHistoricalTopologyDelta, AsmHistoricalTransition, AsmHistory,
    };
    let state = |state_id, transition| AsmDeltaState {
        id: format!("f3d:test:state#{state_id}"),
        parent: "f3d:test:history#1".into(),
        byte_offset: 0,
        state_id,
        version_flag: 0,
        state_flag: 0,
        previous_ref: None,
        next_ref: None,
        node_index: 0,
        partner_ref: None,
        owner_ref: 0,
        bulletin_boards: Vec::new(),
        records: Vec::new(),
        transition,
    };
    let history = AsmHistory::new(
        "f3d:test:history#1".into(),
        0,
        None,
        false,
        vec![
            state(1, None),
            state(
                2,
                Some(AsmHistoricalTransition {
                    geometry_unchanged: false,
                    previous_state_id: Some(1),
                    records: AsmHistoricalEntityDelta::default(),
                    topology: AsmHistoricalTopologyDelta {
                        faces: AsmHistoricalEntityDelta {
                            updated: vec![10],
                            ..Default::default()
                        },
                        ..Default::default()
                    },
                    record_revisions: Vec::new(),
                    rows: AsmHistoricalRowsDelta::default(),
                }),
            ),
        ],
    );
    let operand = member(21, "bounded_face", &[]);
    assert_eq!(
        crate::history::face_motion::offset_face_selection(
            Length::new(2.0).unwrap(),
            &history,
            (&history.states()[1], &history.states()[0]),
            (&input(), &top_moves_up()),
            &operand,
        ),
        Some(vec![10])
    );
    assert_eq!(operand.record_index(), 21);
}
