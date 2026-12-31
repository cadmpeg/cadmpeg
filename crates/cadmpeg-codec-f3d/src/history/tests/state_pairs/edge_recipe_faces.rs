// SPDX-License-Identifier: Apache-2.0
//! Scope history binding through the faces of a scope's edge recipes.

use crate::history::scope_histories;
use cadmpeg_core::serde_erase::json;
use cadmpeg_f3d_native::history_records::{AsmDeltaState, AsmHistoricalTopology};
#[test]
fn scope_binding_reads_the_blob_of_its_edge_recipe_faces() {
    use cadmpeg_f3d_native::records::recipes::{ConstructionRecipe, ConstructionRecipeKind};
    use cadmpeg_f3d_native::records::sketch_links::PersistentSubentityTag;
    use cadmpeg_f3d_native::records::topology::edge_identity::DesignEdgeOperand;
    use cadmpeg_ir::attributes::AttributeTarget;
    use cadmpeg_ir::ids::FaceId;

    let state = |history: &str, state_id: i64, previous_state_id: Option<i64>| {
        (
            AsmDeltaState {
                id: format!("{history}:asm-delta-state#{state_id}"),
                parent: history.into(),
                byte_offset: 0,
                state_id,
                version_flag: 1,
                state_flag: 0,
                previous_ref: None,
                next_ref: previous_state_id,
                node_index: state_id,
                partner_ref: None,
                owner_ref: 0,
                bulletin_boards: Vec::new(),
                records: Vec::new(),
                transition: None,
            },
            Some(AsmHistoricalTopology::default()),
            Vec::new(),
        )
    };
    let history = |source: &str| {
        let id = format!("f3d:asset/Breps.BlobParts/BREP.{source}.smbh:asm-history#1");
        crate::test_support::history::history(
            id.clone(),
            0,
            None,
            false,
            vec![state(&id, 9, Some(2)), state(&id, 2, None)],
        )
    };
    let histories = [history("first"), history("second")];
    let stream = "f3d:Design/BulkStream.dat";
    let mut scope = cadmpeg_f3d_native::records::feature::scope::DesignParameterScope::try_empty(
        &format!("{stream}:design-parameter-scope#100"),
        cadmpeg_f3d_native::records::feature::scope::DesignFeatureKind::Chamfer,
        100,
    )
    .unwrap();
    scope
        .try_edit(|draft| {
            draft.history_state_id = Some(9);
            draft.previous_history_state_id = Some(2);
            draft.layout_fixture_tail();
        })
        .unwrap();
    let scopes = vec![scope.clone()];
    let recipe = ConstructionRecipe {
        id: format!("{stream}:construction-recipe#1"),
        byte_offset: 0,
        kind: ConstructionRecipeKind::Edge,
        design: None,
        recipe_index: 0,
        record_index: Some(cadmpeg_f3d_native::records::identity::RecordedValue {
            value: 40,
            offset: 0,
        }),
    };
    let operand: DesignEdgeOperand = json::from_value(cadmpeg_core::json!({
        "id": format!("{stream}:design-edge-operand#0"),
        "scope_record_index": 100,
        "scope_reference_ordinal": 0,
        "record_index": 101,
        "byte_offset": 0,
        "class_tag": "297",
        "paired_byte_offset": 16,
        "paired_class_tag": "259",
        "recipe_record_index": 104,
        "recipe_record_byte_offset": 32,
        "recipe_id": recipe.id,
        "recipe_prefix_offset": 43,
        "recipe_prefix_bytes": "",
        "recipe_references": [],
        "recipe_program_offset": 0,
        "recipe_program": [],
        "next_record_index": 105,
        "next_byte_offset": 160,
    }))
    .unwrap();
    let tag = |ordinal: u32, face: &str| PersistentSubentityTag {
        id: format!("{stream}:persistent-subentity-tag#{ordinal}"),
        target: AttributeTarget::Face(FaceId::mint(face).unwrap()),
        selector: 1,
        token: cadmpeg_core::text::NonBlankString::new("0").unwrap(),
        token_integer: 0,
        discriminator: 0,
        design_references: vec![40],
        ordinal,
    };
    let bind = |tags: &[PersistentSubentityTag]| {
        scope_histories::read(
            &scopes,
            &[],
            &[],
            crate::history::edge_recipe_scope::Sources {
                operands: std::slice::from_ref(&operand),
                recipes: std::slice::from_ref(&recipe),
                tags,
                primary_brep: None,
            },
            &histories,
            &[],
            &mut Vec::new(),
        )
    };

    let second = [
        tag(1, "f3d:brep/second.smbh/brep:entity#4"),
        tag(2, "f3d:brep/second.smbh/brep:entity#7"),
    ];
    assert_eq!(bind(&second).of(&scope.id), Some(histories[1].id.as_str()));
    let mut past = tag(2, "f3d:brep/first.smbh/brep:entity#7");
    past.set_past();
    assert_eq!(
        bind(&[tag(1, "f3d:brep/second.smbh/brep:entity#4"), past.clone()]).of(&scope.id),
        Some(histories[1].id.as_str())
    );
    assert_eq!(bind(&[past]).of(&scope.id), Some(histories[0].id.as_str()));
    let mixed = [
        tag(1, "f3d:brep/second.smbh/brep:entity#4"),
        tag(2, "f3d:brep/first.smbh/brep:entity#7"),
    ];
    assert_eq!(bind(&mixed).of(&scope.id), None);
    let unqualified = [tag(1, "f3d:brep:entity#4")];
    assert_eq!(bind(&unqualified).of(&scope.id), None);
    let bound_primary = scope_histories::read(
        std::slice::from_ref(&scope),
        &[],
        &[],
        crate::history::edge_recipe_scope::Sources {
            operands: std::slice::from_ref(&operand),
            recipes: std::slice::from_ref(&recipe),
            tags: &unqualified,
            primary_brep: Some("Breps.BlobParts/BREP.first.smbh"),
        },
        &histories,
        &[],
        &mut Vec::new(),
    );
    assert_eq!(bound_primary.of(&scope.id), Some(histories[0].id.as_str()));
    assert_eq!(bind(&[]).of(&scope.id), None);
    let mut discriminated = tag(2, "f3d:brep/first.smbh/brep:entity#7");
    discriminated.discriminator = 0x0400_0200;
    let [plain, _] = second;
    assert_eq!(
        bind(&[plain, discriminated.clone()]).of(&scope.id),
        Some(histories[1].id.as_str())
    );
    assert_eq!(
        bind(&[discriminated]).of(&scope.id),
        Some(histories[0].id.as_str())
    );
}
