// SPDX-License-Identifier: Apache-2.0
//! Datum faces of bodies outside the current model whose names a current face
//! carries too.

use std::collections::HashMap;

use cadmpeg_core::serde_erase::json;
use cadmpeg_ir::ids::FaceId;

use crate::brep::Brep;
use crate::design::decode::operands::operand_candidates::{
    bind_face_operand_candidates, bind_past_datum_faces,
};
use crate::records::dimensions::DesignRecipeReference;
use crate::records::feature::scope::{DesignFeatureKind, DesignParameterScope};
use crate::records::identity::RecordedValue;
use crate::records::recipes::{ConstructionRecipe, ConstructionRecipeKind};
use crate::records::references::DesignClassTag;
use crate::records::sketch_links::PersistentSubentityTag;
use crate::records::topology::face::{DesignFaceOperand, DesignFaceOperandDraft};

const SCOPE: &str = "f3d:Design/BulkStream.dat:scope#7";
const RECIPE: &str = "f3d:Design/BulkStream.dat:construction-recipe#1300";
const ORIGINAL: &str = "f3d:brep/a.smbh/brep:entity#4";
const COPY: &str = "f3d:brep/b.smbh/brep:entity#9";

fn face(id: &str) -> FaceId {
    FaceId::mint(id).expect("identity grammar")
}

/// The tag group of `family` that names `face` by the token 37 and `references`.
fn tag(family: &str, face: &str, selector: i64, references: &[i64]) -> PersistentSubentityTag {
    json::from_value(cadmpeg_core::json!({
        "id": format!("f3d:Design/BulkStream.dat:{family}-subentity-tag#1:{selector}"),
        "target": {"kind": "face", "value": face},
        "selector": selector,
        "token": "37",
        "design_references": references,
        "ordinal": 0,
    }))
    .expect("a tag group")
}

/// An operand of scope 7 whose simple face recipe has the reference 75 and
/// names a face by the token 37 with that reference.
fn operand() -> DesignFaceOperand {
    let class = |tag: &str| DesignClassTag::try_from(tag.to_owned()).expect("a class tag");
    DesignFaceOperand::try_new(DesignFaceOperandDraft {
        id: "f3d:Design/BulkStream.dat:face-operand#200".into(),
        scope_record_index: 7,
        scope_reference_ordinal: 0,
        group: None,
        record_index: 200,
        byte_offset: 1200,
        class_tag: class("297"),
        paired_byte_offset: 1250,
        paired_class_tag: class("259"),
        recipe_record_index: 203,
        recipe_record_byte_offset: 1300,
        recipe_id: RECIPE.into(),
        recipe_prefix_offset: 1311,
        recipe_prefix_bytes: Vec::new(),
        recipe_references: vec![DesignRecipeReference {
            selector: 2,
            selector_offset: 0,
            token: "37".into(),
            token_integer: 0,
            discriminator: 0,
            token_offset: 0,
            design_reference: 75,
            design_reference_offset: 0,
            candidate_faces: Vec::new(),
            candidate_edges: Vec::new(),
            alternate_selector_faces: Vec::new(),
            alternate_selector_edges: Vec::new(),
            operand_offset: None,
        }],
        recipe_kind: ConstructionRecipeKind::Face,
        recipe_program_offset: 1350,
        recipe_program: vec![0, -1],
        recipe_nodes: Vec::new(),
        candidate_faces: Vec::new(),
        unreferenced_candidate_faces: Vec::new(),
        alternate_selector_candidate_faces: Vec::new(),
        preceding_candidate_faces: Vec::new(),
        changed_candidate_faces: Vec::new(),
        historical_support_contexts: Vec::new(),
        resolved_face_slots: Vec::new(),
        resolved_active_face: None,
        next_record_index: 204,
        next_byte_offset: 1411,
    })
    .expect("a face operand")
}

/// The current and the past candidates of the operand on a scope of `kind`,
/// in a model whose current body has a copy of the face that `past` names.
fn candidates(
    kind: DesignFeatureKind,
    bound: bool,
    past: PersistentSubentityTag,
) -> (Vec<FaceId>, Vec<FaceId>) {
    let mut brep = Brep {
        persistent_subentity_tags: vec![tag("persistent", COPY, 2, &[74, 75, 90])],
        ..Brep::default()
    };
    brep.add_past_tags(vec![past]);
    let scope = DesignParameterScope::empty(SCOPE, kind, 7);
    let histories = bound
        .then(|| (SCOPE.to_owned(), "f3d:asm-history#1".to_owned()))
        .into_iter()
        .collect::<HashMap<_, _>>();
    let recipe = ConstructionRecipe {
        id: RECIPE.into(),
        byte_offset: 1330,
        kind: ConstructionRecipeKind::Face,
        design: None,
        recipe_index: 0,
        record_index: Some(RecordedValue {
            value: 75,
            offset: 1310,
        }),
    };
    let recipes = std::slice::from_ref(&recipe);
    let mut operand = operand();
    let operands = std::slice::from_mut(&mut operand);
    bind_face_operand_candidates(operands, recipes, &brep.persistent_subentity_tags);
    bind_past_datum_faces(
        operands,
        std::slice::from_ref(&scope),
        &histories,
        recipes,
        (
            &brep.persistent_subentity_tags,
            &brep.replaced_subentity_tags,
        ),
    );
    (operand.candidate_faces, operand.past_candidate_faces)
}

#[test]
fn a_datum_keeps_the_past_face_whose_names_a_current_face_carries() {
    use DesignFeatureKind::{Draft, WorkAxis, WorkPlane};

    let original = |selector, references: &[i64]| tag("past", ORIGINAL, selector, references);
    let current = vec![face(COPY)];
    for kind in [WorkPlane, WorkAxis] {
        assert_eq!(
            candidates(kind, false, original(2, &[74, 75])),
            (current.clone(), vec![face(ORIGINAL)])
        );
    }
    for (kind, bound, past) in [
        (WorkPlane, true, original(2, &[74, 75])),
        (Draft, false, original(2, &[74, 75])),
        // Another selector, and no reference to the recipe.
        (WorkPlane, false, original(3, &[74, 75])),
        (WorkPlane, false, original(2, &[74])),
    ] {
        assert_eq!(candidates(kind, bound, past), (current.clone(), Vec::new()));
    }
}

#[test]
fn a_past_name_with_another_discriminator_than_the_current_one_stays() {
    let past = |discriminator| PersistentSubentityTag {
        discriminator,
        ..tag("past", ORIGINAL, 2, &[75])
    };
    for (discriminator, stays) in [(0, false), (5, true)] {
        let mut brep = Brep {
            persistent_subentity_tags: vec![tag("persistent", COPY, 2, &[75])],
            ..Brep::default()
        };
        brep.add_past_tags(vec![past(discriminator)]);
        assert_eq!(brep.persistent_subentity_tags.len() == 2, stays);
        assert_eq!(brep.replaced_subentity_tags.is_empty(), stays);
    }
}
