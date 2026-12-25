// SPDX-License-Identifier: Apache-2.0

use crate::history_records::AsmHistory;
use crate::records::feature::work_geometry::DesignVertexRecipe;
use crate::test_support::history::{authored_timeline, set_history_state, three_face_history};
use crate::test_support::work_point::{bound_work_point, placing_recipe, resolved};
use cadmpeg_ir::report::loss::LossNote;
use std::collections::HashMap;

#[test]
fn three_point_recipe_vertices_must_define_the_solved_plane() {
    use cadmpeg_ir::math::Point3;

    let transform = [
        [1.0, 0.0, 0.0, 0.0],
        [0.0, 1.0, 0.0, 0.0],
        [0.0, 0.0, 1.0, 0.0],
        [0.0, 0.0, 0.0, 1.0],
    ];
    assert!(crate::history::vertex_recipes::three_point_plane_matches(
        Some(transform),
        [
            Point3::new(0.0, 0.0, 0.0),
            Point3::new(10.0, 0.0, 0.0),
            Point3::new(0.0, 10.0, 0.0),
        ],
    ));
    assert!(!crate::history::vertex_recipes::three_point_plane_matches(
        Some(transform),
        [
            Point3::new(0.0, 0.0, 0.0),
            Point3::new(10.0, 0.0, 0.0),
            Point3::new(20.0, 0.0, 0.0),
        ],
    ));
    assert!(!crate::history::vertex_recipes::three_point_plane_matches(
        Some(transform),
        [
            Point3::new(0.0, 0.0, 0.0),
            Point3::new(10.0, 0.0, 0.0),
            Point3::new(0.0, 10.0, 1.0),
        ],
    ));
}

const STREAM: &str = "f3d:Design/BulkStream.dat";

/// A vertex recipe at `record_index` whose references have the names 10, 11 and
/// 12, which the faces with these slots carry in the final model.
fn vertex_recipe(
    record_index: u32,
    recipe_id_tail: impl std::fmt::Display,
) -> crate::records::feature::work_geometry::DesignVertexRecipe {
    let reference = |face: i64| {
        crate::test_support::history::unlocated_recipe_reference(1, &face.to_string(), 200, &[face])
    };
    crate::records::feature::work_geometry::DesignVertexRecipe::try_new(
        crate::records::feature::work_geometry::DesignVertexRecipeDraft {
            record_index,
            byte_offset: 0,
            class_tag: crate::records::references::DesignClassTag::try_from("369".to_owned())
                .unwrap(),
            paired_byte_offset: 16,
            paired_class_tag: crate::records::references::DesignClassTag::try_from(
                "261".to_owned(),
            )
            .unwrap(),
            recipe_record_index: record_index + 3,
            recipe_record_byte_offset: 32,
            recipe_id: format!("{STREAM}:construction-recipe#{recipe_id_tail}"),
            recipe_prefix_offset: 43,
            recipe_prefix_bytes: Vec::new(),
            recipe_references: vec![reference(10), reference(11), reference(12)],
            recipe_program_offset: 4,
            recipe_program: vec![0],
            resolution: None,
            next_record_index: record_index + 5,
            next_byte_offset: 200,
        },
    )
    .unwrap()
}

/// The history `id` whose state `state_id` names the faces as
/// [`vertex_recipe`] does.
fn named_history(id: &str, state_id: i64) -> AsmHistory {
    three_face_history(id, state_id, ["10", "11", "12"], 200)
}

/// What `recipe` resolves to as the vertex of a work point, and the losses.
fn read(
    recipe: DesignVertexRecipe,
    before: &[(i64, Option<&str>)],
    histories: &[AsmHistory],
) -> (Option<(i64, i64)>, Vec<LossNote>) {
    let (work_point, losses) = bound_work_point(STREAM, recipe, before, histories);
    (resolved(placing_recipe(&work_point)), losses)
}

#[test]
fn work_point_vertex_recipe_resolves_common_historical_vertex() {
    let histories = [named_history("f3d:history", 4)];
    let recipe = vertex_recipe(202, "vertex");
    let mut ambiguous = recipe.clone();
    assert_eq!(
        read(recipe, &[(4, None)], &histories),
        (Some((4, 40)), Vec::new())
    );

    // One name leaves the three vertices of its face.
    ambiguous.recipe_references.truncate(1);
    assert_eq!(read(ambiguous, &[(4, None)], &histories).0, None);
}

#[test]
fn a_vertex_recipe_takes_the_faces_that_carry_its_names_in_the_input_state() {
    // A later operation moved the name 12 from face slot 12 to face slot 99.
    let mut moved = vertex_recipe(202, "vertex");
    moved.recipe_references[2].candidate_faces = vec![crate::ids::brep_face_id(99)];
    let histories = [named_history("f3d:history", 4)];
    let (work_point, _) = bound_work_point(STREAM, moved.clone(), &[(4, None)], &histories);
    let recipe = placing_recipe(&work_point);
    assert_eq!(resolved(recipe), Some((4, 40)));
    // The record states the faces of the final model.
    assert_eq!(recipe.recipe_references, moved.recipe_references);

    // No face of the state carries the name 12.
    let unnamed = [three_face_history(
        "f3d:history",
        4,
        ["10", "11", "13"],
        200,
    )];
    let recipe = vertex_recipe(202, "vertex");
    assert_eq!(read(recipe, &[(4, None)], &unnamed).0, None);
}

#[test]
fn a_vertex_recipe_reads_the_history_that_the_feature_before_it_is_bound_to() {
    let histories = [
        three_face_history("f3d:first", 4, ["1", "2", "3"], 200),
        named_history("f3d:second", 4),
    ];
    let read = |history| read(vertex_recipe(202, "vertex"), &[(4, history)], &histories).0;
    assert_eq!(read(Some("f3d:second")), Some((4, 40)));
    assert_eq!(read(Some("f3d:first")), None);
    // Both histories hold the state 4, so an unbound feature leaves it open.
    assert_eq!(read(None), None);
}

#[test]
fn a_vertex_recipe_prefers_the_state_of_the_nearest_feature() {
    let histories = [
        named_history("f3d:body", 4),
        named_history("f3d:copy", 5),
        three_face_history("f3d:other", 6, ["1", "2", "3"], 200),
    ];
    let read = |before: &[i64]| {
        let before = before.iter().map(|&state| (state, None));
        read(
            vertex_recipe(202, "vertex"),
            &before.collect::<Vec<_>>(),
            &histories,
        )
    };
    // The body and its copy both agree.
    assert_eq!(read(&[4, 5]), (Some((5, 40)), Vec::new()));
    assert_eq!(read(&[5, 4]), (Some((4, 40)), Vec::new()));
    // The nearest feature changes a body without the names.
    assert_eq!(read(&[4, 6]), (Some((4, 40)), Vec::new()));
    let (latest, losses) = read(&[5, 4, 6]);
    assert_eq!(latest, Some((4, 40)));
    let [loss] = losses.as_slice() else {
        panic!("one loss: {losses:#?}");
    };
    assert_eq!(
        loss.code,
        crate::loss::F3dLossCode::FeatureDatumRecipeAssumed.kind()
    );
    assert!(loss.message.contains("history state 4"), "{}", loss.message);
}

#[test]
fn a_three_point_plane_that_its_frame_does_not_name_needs_a_checked_resolution() {
    use crate::records::{
        feature::scope::{
            DesignFeatureKind, DesignParameterScope, DesignScopePayloadMut,
            DesignWorkPlaneReference, DesignWorkPlaneTransform,
        },
        feature::work_geometry::DesignWorkPlaneConstruction,
    };

    let mut extrude = DesignParameterScope::empty(
        &format!("{STREAM}:design-parameter-scope#100"),
        DesignFeatureKind::Extrude,
        100,
    );
    set_history_state(&mut extrude, 4);
    let plane = |frame_reference: Option<u32>| {
        let mut scope = DesignParameterScope::empty(
            &format!("{STREAM}:design-parameter-scope#200"),
            DesignFeatureKind::WorkPlane,
            200,
        );
        if let DesignScopePayloadMut::WorkPlane(slot) = scope.payload_mut() {
            *slot = Some(DesignWorkPlaneTransform {
                work_plane_transform: [
                    [1.0, 0.0, 0.0, 0.0],
                    [0.0, 1.0, 0.0, 0.0],
                    [0.0, 0.0, 1.0, 0.0],
                    [0.0, 0.0, 0.0, 1.0],
                ]
                .try_into()
                .unwrap(),
                work_plane_transform_offset: 0,
                reference: frame_reference.map(|work_plane_reference| DesignWorkPlaneReference {
                    work_plane_reference,
                    work_plane_reference_offset: 0,
                }),
                work_plane_construction: Some(
                    DesignWorkPlaneConstruction::try_new(
                        201,
                        Box::new([202, 207, 212].map(|record| vertex_recipe(record, record))),
                    )
                    .unwrap(),
                ),
                input_selections: None,
                work_plane_entity: None,
            });
        }
        scope
    };
    let history = named_history("f3d:history", 4);
    let timeline = authored_timeline(STREAM, &[100, 200]);
    let bind = |frame_reference: Option<u32>, histories: &[crate::history_records::AsmHistory]| {
        let mut scopes = vec![extrude.clone(), plane(frame_reference)];
        let losses = crate::history::vertex_recipes::bind_vertex_recipe_history(
            &mut scopes,
            std::slice::from_ref(&timeline),
            histories,
            &HashMap::new(),
        )
        .expect("authored WorkPlane history");
        (scopes.remove(1), losses)
    };

    // The three recipes select one vertex, so they do not define the plane.
    for (histories, reason) in [
        (
            std::slice::from_ref(&history),
            "its three vertices are not distinct",
        ),
        (&[][..], "no history holds its preceding history state once"),
    ] {
        let (unreferenced, losses) = bind(None, histories);
        assert!(unreferenced.work_plane_construction().is_none());
        let [withheld] = losses.as_slice() else {
            panic!("one loss: {losses:#?}");
        };
        assert_eq!(
            withheld.code,
            crate::loss::F3dLossCode::WorkPlaneThreePointUnchecked.kind()
        );
        assert!(withheld.message.contains(reason), "{}", withheld.message);
        let (referenced, losses) = bind(Some(299), histories);
        assert!(losses.is_empty(), "{losses:#?}");
        let construction = referenced
            .work_plane_construction()
            .expect("a referenced frame keeps its construction");
        assert!(construction
            .inputs()
            .iter()
            .all(|input| input.resolution.is_none()));
    }
}
