// SPDX-License-Identifier: Apache-2.0

use super::bind_datum_face_history;
use crate::history::scope_histories::HistoryDraft;
use cadmpeg_f3d_native::history_records::{
    AsmDeltaState, AsmHistoricalPersistentSubentityTag, AsmHistoricalTopology, AsmHistory,
};
use cadmpeg_f3d_native::records::dimensions::DesignRecipeReference;
use cadmpeg_f3d_native::records::entity_header::DesignFeatureTimeline;
use cadmpeg_f3d_native::records::feature::scope::{DesignFeatureKind, DesignParameterScope};
use cadmpeg_f3d_native::records::identity::RecordedValue;
use cadmpeg_f3d_native::records::recipes::{ConstructionRecipe, ConstructionRecipeKind};
use cadmpeg_f3d_native::records::topology::body_recipe::AsmHistoricalEntityKind;
use cadmpeg_f3d_native::records::topology::face::{DesignFaceOperand, DesignFaceOperandDraft};
use cadmpeg_ir::ids::FaceId;

const STREAM: &str = "f3d:Design/BulkStream.dat";
const REFERENCE: i32 = 301;

fn face(slot: i64) -> FaceId {
    FaceId::mint(cadmpeg_f3d_native::ids::brep_entity_id(slot)).expect("identity grammar")
}

fn scope(kind: DesignFeatureKind, record: u32, state: Option<i64>) -> DesignParameterScope {
    let mut scope = DesignParameterScope::try_empty(
        &format!("{STREAM}:design-parameter-scope#{record}"),
        kind,
        record,
    )
    .unwrap();
    scope
        .try_edit(|draft| draft.history_state_id = state)
        .unwrap();
    scope
}

fn timeline(records: [u64; 2]) -> DesignFeatureTimeline {
    crate::design::test_support::timeline_with(STREAM, 0, 1, 0, 1, &records)
}

fn tag(slot: i64, token: &str, reference: i64) -> AsmHistoricalPersistentSubentityTag {
    AsmHistoricalPersistentSubentityTag {
        entity_kind: AsmHistoricalEntityKind::Face,
        entity_ref: slot,
        selector: 1,
        token: token.into(),
        token_integer: 0,
        discriminator: 0,
        design_references: vec![reference].into(),
        ordinal: 0,
    }
}

fn tagged_history(id: &str, tags: Vec<AsmHistoricalPersistentSubentityTag>) -> AsmHistory {
    let topology = AsmHistoricalTopology {
        faces: vec![10, 11].into(),
        persistent_subentity_tags: tags.into(),
        ..AsmHistoricalTopology::default()
    };
    crate::test_support::history::history(
        id.into(),
        0,
        None,
        false,
        vec![(
            AsmDeltaState {
                id: format!("{id}:state#4"),
                parent: id.into(),
                byte_offset: 0,
                state_id: 4,
                version_flag: 1,
                state_flag: 0,
                previous_ref: None,
                next_ref: None,
                node_index: 0,
                partner_ref: None,
                owner_ref: 0,
                bulletin_boards: Vec::new(),
                records: Vec::new(),
                transition: None,
            },
            Some(topology),
            Vec::new(),
        )],
    )
}

fn operand() -> DesignFaceOperand {
    let mut operand = DesignFaceOperand::try_new(DesignFaceOperandDraft {
        id: format!("{STREAM}:face-operand#201"),
        scope_record_index: 200,
        scope_reference_ordinal: 0,
        group: None,
        record_index: 201,
        byte_offset: 10,
        class_tag: "256".to_owned().try_into().unwrap(),
        paired_byte_offset: 30,
        paired_class_tag: "257".to_owned().try_into().unwrap(),
        recipe_record_index: 204,
        recipe_record_byte_offset: 40,
        recipe_id: format!("{STREAM}:construction-recipe#204"),
        recipe_prefix_offset: 51,
        recipe_prefix_bytes: Vec::new(),
        recipe_references: Vec::new(),
        recipe_kind: ConstructionRecipeKind::Face,
        recipe_program_offset: 60,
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
        next_record_index: 205,
        next_byte_offset: 70,
    })
    .unwrap();
    operand.candidate_faces = vec![face(99)];
    operand.recipe_references = vec![DesignRecipeReference {
        selector: 1,
        selector_offset: 0,
        token: "4".into(),
        token_integer: 0,
        discriminator: 0,
        token_offset: 0,
        design_reference: i64::from(REFERENCE),
        design_reference_offset: 0,
        candidate_faces: vec![face(99)],
        candidate_edges: Vec::new(),
        alternate_selector_faces: Vec::new(),
        alternate_selector_edges: Vec::new(),
        operand_offset: None,
    }];
    operand
}

fn bind(
    operand: DesignFaceOperand,
    kind: DesignFeatureKind,
    state: Option<i64>,
    order: [u64; 2],
    history: AsmHistory,
) -> DesignFaceOperand {
    bind_in_blobs(operand, (kind, state), order, history, false)
}

/// `bind` in a design whose entities name their blob where `named_blobs`.
fn bind_in_blobs(
    mut operand: DesignFaceOperand,
    (kind, state): (DesignFeatureKind, Option<i64>),
    order: [u64; 2],
    history: AsmHistory,
    named_blobs: bool,
) -> DesignFaceOperand {
    let scopes = [
        scope(DesignFeatureKind::Extrude, 100, Some(4)),
        scope(kind, 200, state),
    ];
    let recipes = [ConstructionRecipe {
        id: operand.recipe_id.clone(),
        byte_offset: 0,
        kind: ConstructionRecipeKind::Face,
        design: None,
        recipe_index: 0,
        record_index: Some(RecordedValue {
            value: REFERENCE,
            offset: 0,
        }),
    }];
    bind_datum_face_history(
        std::slice::from_mut(&mut operand),
        &scopes,
        &[timeline(order)],
        &recipes,
        &[history],
        &HistoryDraft::default(),
        named_blobs,
    )
    .unwrap();
    operand
}

#[test]
fn a_datum_face_recipe_keeps_its_faces_where_the_input_state_is_of_another_brep() {
    let brep_face = |source: &str| {
        FaceId::mint(format!("f3d:brep/{source}/brep:entity#99")).expect("identity grammar")
    };
    let history = || {
        tagged_history(
            "f3d:BREP.first:asm-history#0",
            vec![tag(10, "4", i64::from(REFERENCE))],
        )
    };
    for (source, expected) in [("first", face(10)), ("second", brep_face("second"))] {
        let mut operand = operand();
        operand.candidate_faces = vec![brep_face(source)];
        let bound = bind(
            operand,
            DesignFeatureKind::WorkPlane,
            None,
            [100, 200],
            history(),
        );
        assert_eq!(bound.candidate_faces, [expected]);
    }
}

#[test]
fn a_face_of_the_input_state_names_the_blob_of_its_history_where_the_design_names_blobs() {
    let first = |slot: i64| {
        FaceId::mint(format!("f3d:brep/first/brep:entity#{slot}")).expect("identity grammar")
    };
    let other = i64::from(REFERENCE) + 1;
    for (named, expected) in [
        (true, [first(10), first(11)]),
        (false, [face(10), face(11)]),
    ] {
        let mut operand = operand();
        operand.candidate_faces = vec![first(99)];
        let mut reference = operand.recipe_references[0].clone();
        reference.token = "6".into();
        reference.design_reference = other;
        operand.recipe_references.push(reference);
        // Face 11 carries the recipe's record under a token of no reference.
        let tags = vec![
            tag(10, "4", i64::from(REFERENCE)),
            tag(11, "5", i64::from(REFERENCE)),
            tag(11, "6", other),
        ];
        let bound = bind_in_blobs(
            operand,
            (DesignFeatureKind::WorkPlane, None),
            [100, 200],
            tagged_history("f3d:BREP.first:asm-history#0", tags),
            named,
        );
        assert_eq!(bound.candidate_faces, expected);
        assert_eq!(bound.unreferenced_candidate_faces, expected[1..]);
    }
}

#[test]
fn a_face_of_the_input_state_names_no_blob_whose_name_forms_no_identity() {
    let mut operand = operand();
    operand.candidate_faces = Vec::new();
    let bound = bind_in_blobs(
        operand,
        (DesignFeatureKind::WorkPlane, None),
        [100, 200],
        tagged_history(
            "f3d:BREP.two%20words.smbh:asm-history#0",
            vec![tag(10, "4", i64::from(REFERENCE))],
        ),
        true,
    );
    assert_eq!(bound.candidate_faces, [face(10)]);
}

#[test]
fn a_face_of_the_input_state_carries_the_plain_name_of_its_blob() {
    let mut operand = operand();
    operand.candidate_faces = Vec::new();
    let bound = bind_in_blobs(
        operand,
        (DesignFeatureKind::WorkPlane, None),
        [100, 200],
        tagged_history(
            "f3d:BREP.part%251.smbh:asm-history#0",
            vec![tag(10, "4", i64::from(REFERENCE))],
        ),
        true,
    );
    assert_eq!(
        bound.candidate_faces,
        [FaceId::mint("f3d:brep/part%1.smbh/brep:entity#10").expect("identity grammar")]
    );
}

#[test]
fn a_datum_face_recipe_resolves_in_an_earlier_history_when_another_body_is_more_recent() {
    let first = tagged_history(
        "f3d:BREP.first:asm-history#0",
        vec![tag(10, "4", i64::from(REFERENCE))],
    );
    let second = tagged_history("f3d:BREP.second:asm-history#0", Vec::new());
    let scopes = [
        scope(DesignFeatureKind::Extrude, 100, Some(4)),
        scope(DesignFeatureKind::Extrude, 150, Some(4)),
        scope(DesignFeatureKind::WorkPlane, 200, None),
    ];
    let mut op = operand();
    op.candidate_faces =
        vec![FaceId::mint("f3d:brep/first/brep:entity#99").expect("identity grammar")];
    let recipes = [ConstructionRecipe {
        id: op.recipe_id.clone(),
        byte_offset: 0,
        kind: ConstructionRecipeKind::Face,
        design: None,
        recipe_index: 0,
        record_index: Some(RecordedValue {
            value: REFERENCE,
            offset: 0,
        }),
    }];
    let scope_histories = crate::test_support::history::drafted_histories([
        (scopes[0].id.clone(), first.id.clone()),
        (scopes[1].id.clone(), second.id.clone()),
    ]);
    bind_datum_face_history(
        std::slice::from_mut(&mut op),
        &scopes,
        &[crate::design::test_support::timeline_with(
            STREAM,
            0,
            1,
            0,
            1,
            &[100, 150, 200],
        )],
        &recipes,
        &[first, second],
        &scope_histories,
        false,
    )
    .unwrap();
    assert_eq!(op.candidate_faces, [face(10)]);
}
