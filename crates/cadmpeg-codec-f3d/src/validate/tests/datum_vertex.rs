// SPDX-License-Identifier: Apache-2.0

use crate::design::decode::dimension_frames::{decode_recipe_references, RecipeTags};
use crate::history_records::AsmHistory;
use crate::records::decal::DesignRecordHeader;
use crate::records::feature::work_geometry::{DesignVertexRecipe, DesignVertexRecipeDraft};
use crate::records::recipes::{ConstructionRecipe, ConstructionRecipeKind};
use crate::records::references::DesignClassTag;
use crate::records::sketch_links::PersistentSubentityTag;
use crate::test_support::history::three_face_history;
use crate::test_support::work_point::{
    bound_work_point, placing_recipe, resolved, three_name_prefix,
};
use cadmpeg_ir::attributes::AttributeTarget;

const STREAM: &str = "f3d:Design/BulkStream.dat";
const NAMES: [&str; 3] = ["6", "2", "5"];

/// The state and the vertex that a work point after a feature of the state 4
/// takes, and whether the validator accepts its recipe. In the final model
/// `faces` carry the names. The feature is bound to `history`.
fn resolved_and_valid(
    faces: [i64; 3],
    history: Option<&str>,
    asm_histories: Vec<AsmHistory>,
) -> (Option<(i64, i64)>, bool) {
    let persistent_subentity_tags = (0..)
        .zip(NAMES.into_iter().zip(faces))
        .map(|(ordinal, (token, face))| PersistentSubentityTag {
            id: format!("f3d:design:persistent-subentity-tag#{face}:0"),
            target: AttributeTarget::Face(crate::ids::brep_face_id(face)),
            selector: 1,
            token: cadmpeg_core::text::NonBlankString::new(token.to_owned()).unwrap(),
            token_integer: 0,
            discriminator: 0,
            design_references: vec![301],
            ordinal,
        })
        .collect::<Vec<_>>();
    let prefix = three_name_prefix(NAMES, 301);
    let prefix_end = 143 + u64::try_from(prefix.len()).unwrap();
    let mut references = decode_recipe_references(&prefix, 143);
    assert_eq!(references.len(), 3);
    let tags = RecipeTags::new(&persistent_subentity_tags);
    for reference in &mut references {
        tags.bind(reference, STREAM);
    }
    let class_tag = |tag: &str| DesignClassTag::try_from(tag.to_owned()).unwrap();
    let recipe = DesignVertexRecipe::try_new(DesignVertexRecipeDraft {
        record_index: 200,
        byte_offset: 100,
        class_tag: class_tag("369"),
        paired_byte_offset: 111,
        paired_class_tag: class_tag("261"),
        recipe_record_index: 203,
        recipe_record_byte_offset: 132,
        recipe_id: format!("{STREAM}:construction-recipe#0"),
        recipe_prefix_offset: 143,
        recipe_prefix_bytes: prefix,
        recipe_references: references,
        recipe_program_offset: prefix_end + 4 + 18,
        recipe_program: vec![0],
        resolution: None,
        next_record_index: 205,
        next_byte_offset: prefix_end + 4 + 18 + 4,
    })
    .unwrap();
    let native = crate::native::F3dNative {
        design_record_headers: vec![DesignRecordHeader {
            id: format!("{STREAM}:header#200"),
            record_index: 200,
            class_tag: class_tag("369"),
            byte_offset: 100,
        }],
        construction_recipes: vec![ConstructionRecipe {
            id: recipe.recipe_id.clone(),
            byte_offset: prefix_end + 4,
            kind: ConstructionRecipeKind::Vertex,
            design: None,
            recipe_index: 0,
            record_index: None,
        }],
        persistent_subentity_tags,
        asm_histories,
        ..Default::default()
    };
    let (work_point, _) = bound_work_point(STREAM, recipe, &[(4, history)], &native.asm_histories);
    let recipe = placing_recipe(&work_point);
    crate::test_support::with_decode_context(|decode| {
        let ir = cadmpeg_ir::examples::unit_cube().unwrap();
        let ctx = super::validation_ctx(&ir, &native, decode);
        let valid = super::super::work_geometry::valid_vertex_recipe(
            &ctx,
            &work_point,
            STREAM,
            200,
            recipe,
        );
        (resolved(recipe), valid)
    })
}

#[test]
fn a_vertex_whose_name_moves_later_is_valid() {
    let history = || vec![three_face_history("f3d:history", 4, NAMES, 301)];
    let vertex = Some((4, 40));
    assert_eq!(
        resolved_and_valid([10, 11, 12], None, history()),
        (vertex, true)
    );
    assert_eq!(
        resolved_and_valid([10, 11, 99], None, history()),
        (vertex, true)
    );
}

#[test]
fn a_vertex_of_a_state_id_that_two_histories_hold_is_valid() {
    let histories = vec![
        three_face_history("f3d:first", 4, ["1", "3", "4"], 301),
        three_face_history("f3d:second", 4, NAMES, 301),
    ];
    assert_eq!(
        resolved_and_valid([10, 11, 12], Some("f3d:second"), histories),
        (Some((4, 40)), true)
    );
}
