// SPDX-License-Identifier: Apache-2.0

use crate::history_records::AsmHistory;
use crate::records::feature::work_geometry::{
    DesignVertexRecipe, DesignWorkPointConstruction, DesignWorkPointInput,
    DesignWorkPointInputCarrier, DesignWorkPointRule, DesignWorkPointRuleForm,
};
use crate::test_support::history::{three_face_history, two_scope_timeline};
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

/// An Extrude scope at record 100 that history state 4 precedes.
fn extrude_scope() -> crate::records::feature::scope::DesignParameterScope {
    let mut extrude = crate::records::feature::scope::DesignParameterScope::empty(
        &format!("{STREAM}:design-parameter-scope#100"),
        crate::records::feature::scope::DesignFeatureKind::Extrude,
        100,
    );
    extrude
        .try_edit(|draft| {
            draft.history_state_id = Some(4);
        })
        .unwrap();
    extrude
}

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

/// The history `id` whose state 4 names the faces as [`vertex_recipe`] does.
fn named_history(id: &str) -> AsmHistory {
    three_face_history(id, ["10", "11", "12"], 200)
}

/// `recipe` as the input of a work point at (40, 30, 0) mm after the feature
/// of [`extrude_scope`], after its histories are bound.
fn bound_work_point(
    recipe: DesignVertexRecipe,
    histories: &[AsmHistory],
    scope_histories: &HashMap<String, String>,
) -> DesignVertexRecipe {
    let mut work_point = crate::records::feature::scope::DesignParameterScope::empty(
        &format!("{STREAM}:design-parameter-scope#200"),
        crate::records::feature::scope::DesignFeatureKind::WorkPoint,
        200,
    );
    let carrier = Box::new(DesignWorkPointInputCarrier::VertexRecipe { recipe });
    if let crate::records::feature::scope::DesignScopePayloadMut::WorkPoint(slot) =
        work_point.payload_mut()
    {
        *slot = Some(DesignWorkPointConstruction {
            point_record_index: 201,
            point_record_byte_offset: 0,
            position: crate::test_support::reals([4.0, 3.0, 0.0]),
            position_offset: 0,
            rule: DesignWorkPointRule::try_from(DesignWorkPointRuleForm::Vertex {
                input: DesignWorkPointInput::try_new(202, 0, Some(carrier)).unwrap(),
            })
            .expect("compatible WorkPoint rule"),
            reference_type_offset: 0,
        });
    }
    let mut scopes = vec![extrude_scope(), work_point];
    crate::history::vertex_recipes::bind_vertex_recipe_history(
        &mut scopes,
        &[two_scope_timeline(STREAM, [100, 200])],
        histories,
        scope_histories,
    )
    .expect("authored WorkPoint history");
    let construction = scopes[1]
        .work_point_construction()
        .expect("WorkPoint construction");
    let DesignWorkPointRuleForm::Vertex { input } = construction.rule.form() else {
        panic!("test construction is vertex-based")
    };
    let Some(DesignWorkPointInputCarrier::VertexRecipe { recipe }) = input.carrier() else {
        panic!("test input carries a vertex recipe")
    };
    recipe.clone()
}

/// The state and the vertex slot that `recipe` resolves to.
fn resolved(recipe: &DesignVertexRecipe) -> Option<(i64, i64)> {
    let resolution = recipe.resolution?;
    Some((resolution.state_id, resolution.vertex_slot()))
}

#[test]
fn work_point_vertex_recipe_resolves_common_historical_vertex() {
    let histories = [named_history("f3d:history")];
    let unbound = HashMap::new();
    let recipe = bound_work_point(vertex_recipe(202, "vertex"), &histories, &unbound);
    assert_eq!(resolved(&recipe), Some((4, 40)));

    // One name leaves the three vertices of its face.
    let mut ambiguous = vertex_recipe(202, "vertex");
    ambiguous.recipe_references.truncate(1);
    let ambiguous = bound_work_point(ambiguous, &histories, &unbound);
    assert_eq!(resolved(&ambiguous), None);
}

#[test]
fn a_vertex_recipe_takes_the_faces_that_carry_its_names_in_the_input_state() {
    // A later operation moved the name 12 from face slot 12 to face slot 99.
    let mut recipe = vertex_recipe(202, "vertex");
    recipe.recipe_references[2].candidate_faces = vec![crate::ids::brep_face_id(99)];
    let recipe = bound_work_point(recipe, &[named_history("f3d:history")], &HashMap::new());
    assert_eq!(resolved(&recipe), Some((4, 40)));
    assert_eq!(
        recipe.recipe_references[2].candidate_faces,
        [crate::ids::brep_face_id(12)]
    );

    // No face of the state carries the name 12.
    let mut recipe = vertex_recipe(202, "vertex");
    recipe.recipe_references[2].candidate_faces = vec![crate::ids::brep_face_id(12)];
    let unnamed = three_face_history("f3d:history", ["10", "11", "13"], 200);
    let recipe = bound_work_point(recipe, &[unnamed], &HashMap::new());
    assert_eq!(resolved(&recipe), None);
    assert_eq!(
        recipe.recipe_references[2].candidate_faces,
        [crate::ids::brep_face_id(12)]
    );
}

#[test]
fn a_vertex_recipe_reads_the_history_that_the_feature_before_it_is_bound_to() {
    let histories = [
        three_face_history("f3d:first", ["1", "2", "3"], 200),
        named_history("f3d:second"),
    ];
    let bound = |history: &str| HashMap::from([(extrude_scope().id, history.to_owned())]);
    let read = |scope_histories: &HashMap<String, String>| {
        let recipe = vertex_recipe(202, "vertex");
        resolved(&bound_work_point(recipe, &histories, scope_histories))
    };
    assert_eq!(read(&bound("f3d:second")), Some((4, 40)));
    assert_eq!(read(&bound("f3d:first")), None);
    // Both histories hold the state 4, so an unbound feature leaves it open.
    assert_eq!(read(&HashMap::new()), None);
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

    let extrude = extrude_scope();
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
    let history = named_history("f3d:history");
    let timeline = two_scope_timeline(STREAM, [100, 200]);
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
