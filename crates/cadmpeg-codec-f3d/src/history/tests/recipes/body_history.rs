// SPDX-License-Identifier: Apache-2.0

use super::direct_body_fixture;
use crate::history::binding_histories::BindingHistories;
use crate::history::body_recipe_operands::bind_body_recipe_operand_history_candidates;
use crate::history_records::{
    AsmDeltaState, AsmHistoricalCarrierBinding, AsmHistoricalRelation, AsmHistoricalTopology,
    AsmHistory,
};

/// A state of the `BREP.input` history with the given topology.
fn recipe_state(
    state_id: i64,
    topology: AsmHistoricalTopology,
    next_ref: Option<i64>,
) -> crate::test_support::history::State {
    (
        AsmDeltaState {
            id: format!("f3d:Breps.BlobParts/BREP.input:asm-delta-state#{state_id}"),
            parent: "history".into(),
            byte_offset: 0,
            state_id,
            version_flag: 1,
            state_flag: 0,
            previous_ref: None,
            next_ref,
            node_index: state_id,
            partner_ref: None,
            owner_ref: 0,
            bulletin_boards: Vec::new(),
            records: Vec::new(),
            transition: None,
        },
        Some(topology),
        Vec::new(),
    )
}

fn body_recipe_history_fixture() -> (
    crate::records::feature::scope::DesignParameterScope,
    AsmHistory,
    Vec<crate::records::topology::body_recipe::DesignBodyRecipeOperand>,
    cadmpeg_ir::ids::FaceId,
) {
    use cadmpeg_ir::ids::FaceId;

    let mut scope = crate::records::feature::scope::DesignParameterScope::empty(
        "f3d:Design/BulkStream.dat:design-parameter-scope#10",
        crate::records::feature::scope::DesignFeatureKind::Extrude,
        10,
    );
    scope
        .try_edit(|draft| {
            draft.history_state_id = Some(2);
        })
        .unwrap();
    let candidate = FaceId::mint("f3d:brep:entity#10").expect("identity grammar");
    let operands = vec![
        crate::records::topology::body_recipe::DesignBodyRecipeOperand::try_new(
            crate::records::topology::body_recipe::DesignBodyRecipeOperandDraft {
                id: "f3d:Design/BulkStream.dat:design-body-recipe-operand#21".into(),
                scope_record_index: 10,
                owner: crate::records::topology::body_recipe::DesignOperandOwner::Group {
                    group_record_index: 20,
                    group_member_ordinal: 0,
                },
                record_index: 21,
                byte_offset: 0,
                class_tag: crate::records::references::DesignClassTag::try_from("365".to_owned())
                    .unwrap(),
                asset_id: crate::records::mesh::DesignRelaxedGuidText::try_from(
                    "0a1b2c3d-4e5f-4a6b-8c7d-9e0f1a2b3c4d".to_owned(),
                )
                .unwrap(),
                asset_id_offset: 56,
                context_id: crate::records::mesh::DesignRelaxedGuidText::try_from(
                    "1b2c3d4e-5f6a-4b7c-8d9e-0f1a2b3c4d5e".to_owned(),
                )
                .unwrap(),
                context_id_offset: 132,
                selector_tail: None,

                references: vec![
                    crate::records::topology::body_recipe::DesignBodyRecipeReference {
                        design_reference: 301,
                        design_reference_offset: 25,
                        form: 33,
                        form_offset: 33,
                        candidate_faces: vec![candidate.clone()],
                        preceding_candidate_faces: Vec::new(),
                        preceding_body_slots: Vec::new(),
                    },
                ],
                nested_record_index: 24,
                nested_record_index_offset: 38,
                recipe_id: "recipe".into(),
                resolved_face_slot: None,
                resolved_body_state_id: None,
                resolved_body_slot: None,
                resolved_body_face_slots: Vec::new(),
                next_record_index: 25,
                next_byte_offset: 256,
            },
        )
        .unwrap(),
    ];
    let relation = |owner_ref, member_refs| AsmHistoricalRelation {
        owner_ref,
        member_refs,
    };
    let topology = AsmHistoricalTopology {
        bodies: vec![1, 4],
        regions: vec![2, 5],
        shells: vec![3, 6],
        faces: vec![10, 11, 12, 20],
        surfaces: vec![100, 101, 102, 200],
        body_regions: vec![relation(1, vec![2]), relation(4, vec![5])].into(),
        region_shells: vec![relation(2, vec![3]), relation(5, vec![6])].into(),
        shell_faces: vec![relation(3, vec![10, 11, 12]), relation(6, vec![20])].into(),
        shell_wire_edges: vec![relation(3, Vec::new()), relation(6, Vec::new())].into(),
        shell_free_vertices: vec![relation(3, Vec::new()), relation(6, Vec::new())].into(),
        face_loops: vec![
            relation(10, Vec::new()),
            relation(11, Vec::new()),
            relation(12, Vec::new()),
            relation(20, Vec::new()),
        ]
        .into(),
        face_surfaces: vec![
            AsmHistoricalCarrierBinding {
                entity: 10,
                carrier: 100,
            },
            AsmHistoricalCarrierBinding {
                entity: 11,
                carrier: 101,
            },
            AsmHistoricalCarrierBinding {
                entity: 12,
                carrier: 102,
            },
            AsmHistoricalCarrierBinding {
                entity: 20,
                carrier: 200,
            },
        ]
        .into(),
        ..AsmHistoricalTopology::default()
    };
    let state = recipe_state;
    let previous = state(1, topology.clone(), None);
    let current = state(2, topology, Some(1));
    let history = crate::test_support::history::history(
        "history".into(),
        0,
        None,
        false,
        vec![current, previous],
    );

    (scope, history, operands, candidate)
}

#[test]
fn body_recipe_history_resolves_the_complete_input_body_boundary() {
    let (scope, history, mut operands, candidate) = body_recipe_history_fixture();
    bind_body_recipe_operand_history_candidates(
        &mut operands,
        &[],
        std::slice::from_ref(&scope),
        BindingHistories::Shared(std::slice::from_ref(&history)),
    )
    .unwrap();

    assert_eq!(
        operands[0].references()[0].preceding_candidate_faces,
        [candidate]
    );
    assert_eq!(operands[0].references()[0].preceding_body_slots, [1]);
    assert_eq!(operands[0].resolved_face_slot, Some(10));
    assert_eq!(operands[0].resolved_body_state_id, Some(1));
    assert_eq!(operands[0].resolved_body_slot, Some(1));
    assert_eq!(operands[0].resolved_body_face_slots, [10, 11, 12]);
}

#[test]
fn complete_body_boundary_rejects_incomplete_or_ambiguous_incidence() {
    let relation = |owner_ref, member_refs| AsmHistoricalRelation {
        owner_ref,
        member_refs,
    };
    let topology = AsmHistoricalTopology {
        bodies: vec![1],
        regions: vec![2],
        shells: vec![3],
        faces: vec![10, 11],
        body_regions: vec![relation(1, vec![2])].into(),
        region_shells: vec![relation(2, vec![3])].into(),
        shell_faces: vec![relation(3, vec![10, 11])].into(),
        ..AsmHistoricalTopology::default()
    };
    assert_eq!(
        crate::history::body_index::CompleteBodyIndex::new(&topology).faces(1),
        Some(vec![10, 11])
    );

    let mut incomplete = topology.clone();
    incomplete.shell_faces[0].member_refs.clear();
    assert_eq!(
        crate::history::body_index::CompleteBodyIndex::new(&incomplete).faces(1),
        None
    );

    let mut ambiguous = topology;
    ambiguous.shell_faces.push(relation(4, vec![10]));
    assert_eq!(
        crate::history::body_index::CompleteBodyIndex::new(&ambiguous).faces(1),
        None
    );
}

/// The fixture operand with `candidate` as its one candidate face, bound
/// against a preceding state that holds `bodies` and none of the operand's
/// faces.
fn sole_body_case(candidate: &str, bodies: Vec<i64>) -> Option<i64> {
    linked_sole_body_case(
        crate::records::feature::scope::DesignFeatureKind::Extrude,
        candidate,
        bodies,
        None,
    )
}

/// A scope of `kind` at `record_index` that makes history state `state_id`.
fn scope_of_state(
    kind: crate::records::feature::scope::DesignFeatureKind,
    record_index: u32,
    state_id: i64,
) -> crate::records::feature::scope::DesignParameterScope {
    let mut scope = crate::records::feature::scope::DesignParameterScope::empty(
        &format!("f3d:Design/BulkStream.dat:design-parameter-scope#{record_index}"),
        kind,
        record_index,
    );
    scope
        .try_edit(|draft| {
            draft.history_state_id = Some(state_id);
        })
        .unwrap();
    scope
}

/// `sole_body_case` for a scope of `kind`, with the design link
/// `(7, design_id, 8)` on body 7.
fn linked_sole_body_case(
    kind: crate::records::feature::scope::DesignFeatureKind,
    candidate: &str,
    bodies: Vec<i64>,
    design_id: Option<&str>,
) -> Option<i64> {
    charged_sole_body_case(kind, candidate, bodies, design_id, false).0
}

/// `linked_sole_body_case` with the codes of the losses that the binding
/// charges, for a link whose group states its length or another one.
fn charged_sole_body_case(
    kind: crate::records::feature::scope::DesignFeatureKind,
    candidate: &str,
    bodies: Vec<i64>,
    design_id: Option<&str>,
    length_assumed: bool,
) -> (Option<i64>, Vec<cadmpeg_ir::report::loss::LossKind>) {
    let (_, _, mut operands, _) = body_recipe_history_fixture();
    let scope = scope_of_state(kind, 10, 2);
    for reference in operands[0].reference_bindings_mut() {
        *reference.candidate_faces =
            vec![cadmpeg_ir::ids::FaceId::mint(candidate).expect("identity grammar")];
    }
    let topology = AsmHistoricalTopology {
        bodies,
        body_design_links: design_id
            .map(
                |design_id| crate::history_records::AsmHistoricalBodyDesignLink {
                    body: 7,
                    design_id: design_id.to_owned(),
                    design_reference: 8,
                    length_assumed,
                },
            )
            .into_iter()
            .collect::<Vec<_>>()
            .into(),
        ..AsmHistoricalTopology::default()
    };
    let history = crate::test_support::history::history(
        "history".into(),
        0,
        None,
        false,
        vec![
            recipe_state(2, topology.clone(), Some(1)),
            recipe_state(1, topology, None),
        ],
    );
    let losses = bind_body_recipe_operand_history_candidates(
        &mut operands,
        &[],
        std::slice::from_ref(&scope),
        BindingHistories::Shared(std::slice::from_ref(&history)),
    )
    .unwrap();
    (
        operands[0].resolved_body_slot,
        losses.into_iter().map(|(_, loss)| loss.code).collect(),
    )
}

#[test]
fn a_body_operand_of_the_same_brep_selects_the_only_body_of_its_state() {
    assert_eq!(sole_body_case("f3d:brep:entity#99", vec![7]), Some(7));
    assert_eq!(
        sole_body_case("f3d:brep/input/brep:entity#99", vec![7]),
        Some(7)
    );
}

#[test]
fn a_body_operand_keeps_an_open_slot_in_a_state_of_two_bodies_or_of_another_brep() {
    assert_eq!(sole_body_case("f3d:brep:entity#99", vec![7, 8]), None);
    assert_eq!(
        sole_body_case("f3d:brep/other/brep:entity#99", vec![7]),
        None
    );
}

#[test]
fn a_combine_operand_does_not_select_an_only_body_that_an_unnamed_feature_made() {
    use crate::records::feature::scope::DesignFeatureKind;
    // The one face clause of the operand names Design reference 301.
    let case = |kind, design_id| {
        linked_sole_body_case(kind, "f3d:brep:entity#99", vec![7], Some(design_id))
    };
    assert_eq!(case(DesignFeatureKind::Combine, "301"), Some(7));
    assert_eq!(case(DesignFeatureKind::Combine, "303"), None);
    for kind in [DesignFeatureKind::Extrude, DesignFeatureKind::Hole] {
        assert_eq!(case(kind, "303"), Some(7));
    }
}

#[test]
fn a_combine_operand_refused_by_a_link_of_another_stated_length_is_charged() {
    use crate::records::feature::scope::DesignFeatureKind;
    let case = |kind, assumed| {
        charged_sole_body_case(kind, "f3d:brep:entity#99", vec![7], Some("303"), assumed)
    };
    assert_eq!(
        case(DesignFeatureKind::Combine, true),
        (
            None,
            vec![crate::loss::F3dLossCode::BodyLinkLengthAssumed.kind()]
        )
    );
    assert_eq!(case(DesignFeatureKind::Combine, false), (None, Vec::new()));
    assert_eq!(
        case(DesignFeatureKind::Extrude, true),
        (Some(7), Vec::new())
    );
}

#[test]
fn an_operand_refused_the_only_body_takes_no_slot_from_its_recipe_identity() {
    let recipe = crate::records::recipes::ConstructionRecipe {
        id: "recipe".into(),
        byte_offset: 0,
        kind: crate::records::recipes::ConstructionRecipeKind::Body,
        design: Some(crate::records::recipes::ConstructionRecipeDesign {
            id: crate::records::identity::RecordedValue {
                value: "301".into(),
                offset: 0,
            },
            selector: Some(crate::records::recipes::ConstructionRecipeSelector {
                value: 5,
                byte_offset: 0,
            }),
        }),
        recipe_index: 0,
        record_index: None,
    };
    let only_body = |design_id: &str| AsmHistoricalTopology {
        bodies: vec![7],
        body_design_links: vec![crate::history_records::AsmHistoricalBodyDesignLink {
            body: 7,
            design_id: design_id.into(),
            design_reference: 8,
            length_assumed: false,
        }]
        .into(),
        ..AsmHistoricalTopology::default()
    };
    // Scope 10 enters state 1, whose body has the link `first`. Scope 11
    // enters state 3, whose body has the link of the operand's clause.
    let slots = |first: &str| {
        let operand = |scope_record_index, id: &str| {
            let (_, _, mut operands, _) = body_recipe_history_fixture();
            let mut draft = operands.remove(0).into_draft();
            draft.id = id.into();
            draft.scope_record_index = scope_record_index;
            draft.references[0].candidate_faces =
                vec![cadmpeg_ir::ids::FaceId::mint("f3d:brep:entity#99").unwrap()];
            crate::records::topology::body_recipe::DesignBodyRecipeOperand::try_new(draft).unwrap()
        };
        let mut operands = [
            operand(
                10,
                "f3d:Design/BulkStream.dat:design-body-recipe-operand#21",
            ),
            operand(
                11,
                "f3d:Design/BulkStream.dat:design-body-recipe-operand#22",
            ),
        ];
        let scopes = [
            scope_of_state(
                crate::records::feature::scope::DesignFeatureKind::Combine,
                10,
                2,
            ),
            scope_of_state(
                crate::records::feature::scope::DesignFeatureKind::Extrude,
                11,
                4,
            ),
        ];
        let history = crate::test_support::history::history(
            "history".into(),
            0,
            None,
            false,
            vec![
                recipe_state(4, only_body("301"), Some(3)),
                recipe_state(3, only_body("301"), Some(2)),
                recipe_state(2, only_body(first), Some(1)),
                recipe_state(1, only_body(first), None),
            ],
        );
        bind_body_recipe_operand_history_candidates(
            &mut operands,
            std::slice::from_ref(&recipe),
            &scopes,
            BindingHistories::Shared(std::slice::from_ref(&history)),
        )
        .unwrap();
        operands.map(|operand| operand.resolved_body_slot)
    };
    assert_eq!(slots("301"), [Some(7), Some(7)]);
    assert_eq!(slots("303"), [None, Some(7)]);
}

/// The slots of three operands with one recipe identity. The first enters a
/// state whose body 7 has the design link that the recipe stores. The second
/// enters a state whose body 7 has another link, in the same history or in
/// another one. The scope of the third has no history state, or with
/// `shared_pair` a state pair that both histories hold. With `linked_twice`,
/// a further history links the recipe to its body 9. Also gives the losses.
fn identity_slots(
    same_history: bool,
    shared_pair: bool,
    linked_twice: bool,
) -> ([Option<i64>; 3], Vec<cadmpeg_ir::report::loss::LossNote>) {
    use crate::records::feature::scope::DesignFeatureKind;

    let recipe = crate::records::recipes::ConstructionRecipe {
        id: "recipe".into(),
        byte_offset: 0,
        kind: crate::records::recipes::ConstructionRecipeKind::Body,
        design: Some(crate::records::recipes::ConstructionRecipeDesign {
            id: crate::records::identity::RecordedValue {
                value: "2036".into(),
                offset: 0,
            },
            selector: Some(crate::records::recipes::ConstructionRecipeSelector {
                value: 8,
                byte_offset: 0,
            }),
        }),
        recipe_index: 0,
        record_index: None,
    };
    let bodies = |design_id: &str| AsmHistoricalTopology {
        bodies: vec![7, 9],
        body_design_links: vec![crate::history_records::AsmHistoricalBodyDesignLink {
            body: 7,
            design_id: design_id.into(),
            design_reference: 8,
            length_assumed: false,
        }]
        .into(),
        ..AsmHistoricalTopology::default()
    };
    let operand = |scope_record_index, id: &str| {
        let (_, _, mut operands, _) = body_recipe_history_fixture();
        let mut draft = operands.remove(0).into_draft();
        draft.id = id.into();
        draft.scope_record_index = scope_record_index;
        draft.references[0].candidate_faces =
            vec![cadmpeg_ir::ids::FaceId::mint("f3d:brep:entity#99").unwrap()];
        crate::records::topology::body_recipe::DesignBodyRecipeOperand::try_new(draft).unwrap()
    };
    let mut operands = [
        operand(
            10,
            "f3d:Design/BulkStream.dat:design-body-recipe-operand#21",
        ),
        operand(
            11,
            "f3d:Design/BulkStream.dat:design-body-recipe-operand#22",
        ),
        operand(
            12,
            "f3d:Design/BulkStream.dat:design-body-recipe-operand#23",
        ),
    ];
    let mut unplaced = crate::records::feature::scope::DesignParameterScope::empty(
        "f3d:Design/BulkStream.dat:design-parameter-scope#12",
        DesignFeatureKind::RemoveBody,
        12,
    );
    if shared_pair {
        unplaced
            .try_edit(|draft| {
                draft.history_state_id = Some(6);
                draft.previous_history_state_id = Some(5);
                draft.layout_fixture_tail();
            })
            .unwrap();
    }
    let scopes = [
        scope_of_state(DesignFeatureKind::Scale, 10, 2),
        scope_of_state(DesignFeatureKind::Combine, 11, 4),
        unplaced,
    ];
    let mut first = vec![
        recipe_state(2, bodies("2036"), Some(1)),
        recipe_state(1, bodies("2036"), None),
    ];
    let mut second = vec![
        recipe_state(4, bodies("2023"), Some(3)),
        recipe_state(3, bodies("2023"), same_history.then_some(2)),
    ];
    let history =
        |id: &str, states| crate::test_support::history::history(id.into(), 0, None, false, states);
    if shared_pair {
        for (states, older) in [(&mut first, 2), (&mut second, 4)] {
            states.insert(0, recipe_state(5, bodies("2023"), Some(older)));
            states.insert(0, recipe_state(6, bodies("2023"), Some(5)));
        }
    }
    let mut histories = if same_history {
        second.extend(first);
        vec![history("history", second)]
    } else {
        for (delta, _, _) in &mut second {
            delta.id = format!(
                "f3d:Breps.BlobParts/BREP.other:asm-delta-state#{}",
                delta.state_id
            );
            delta.parent = "other".into();
        }
        vec![history("history", first), history("other", second)]
    };
    if linked_twice {
        let mut bodies = bodies("2036");
        bodies.body_design_links = vec![crate::history_records::AsmHistoricalBodyDesignLink {
            body: 9,
            design_id: "2036".into(),
            design_reference: 8,
            length_assumed: false,
        }]
        .into();
        histories.push(history("further", vec![recipe_state(20, bodies, None)]));
    }
    let losses = bind_body_recipe_operand_history_candidates(
        &mut operands,
        std::slice::from_ref(&recipe),
        &scopes,
        BindingHistories::Shared(&histories),
    )
    .unwrap();
    (
        operands.map(|operand| operand.resolved_body_slot),
        losses.into_iter().map(|(_, loss)| loss).collect(),
    )
}

#[test]
fn an_operand_takes_the_slot_of_its_recipe_identity_only_in_the_same_history() {
    assert_eq!(
        identity_slots(true, false, true).0,
        [Some(7), Some(7), Some(7)]
    );
    assert_eq!(
        identity_slots(false, false, true).0,
        [Some(7), None, Some(7)]
    );
}

#[test]
fn a_body_slot_that_alone_has_the_last_link_of_a_recipe_is_the_body_of_an_operand_without_a_state()
{
    for (same_history, shared_pair) in [(true, false), (false, false), (false, true)] {
        let (slots, losses) = identity_slots(same_history, shared_pair, false);
        assert_eq!(slots[2], Some(7));
        assert!(losses.is_empty(), "{losses:?}");
    }
}

#[test]
fn an_operand_without_a_state_of_one_history_is_charged_for_the_slot_of_its_recipe_identity() {
    for (same_history, shared_pair) in [(true, false), (false, false), (false, true)] {
        let (slots, losses) = identity_slots(same_history, shared_pair, true);
        assert_eq!(slots[2], Some(7));
        let [loss] = losses.as_slice() else {
            panic!("one loss, got {losses:?}");
        };
        assert_eq!(
            loss.code,
            crate::loss::F3dLossCode::HistoricalBodyRecipeHistoryInferred.kind()
        );
        assert!(
            loss.message
                .contains("operand#23 of scope 12: the scope and the operand"),
            "{}",
            loss.message
        );
        assert!(
            loss.message.contains("body slot 7 of history,"),
            "{}",
            loss.message
        );
    }
}

/// The fixture operand bound against a preceding state of bodies 7 and 8,
/// whose last persistent design links are `links`. Each face clause names
/// face 70 of body 7 and face 80 of body 8, or face 99 outside the state
/// when `in_state` is false. The operand's body recipe stores design id
/// `design_id` and `selector`.
fn design_linked_case(
    design_id: &str,
    selector: u32,
    links: &[(i64, i64)],
    in_state: bool,
) -> Option<i64> {
    design_linked_clauses_case(design_id, selector, links, &[in_state])
}

/// `design_linked_case` for an operand with one face clause for each entry
/// of `clauses_in_state`, in order.
fn design_linked_clauses_case(
    design_id: &str,
    selector: u32,
    links: &[(i64, i64)],
    clauses_in_state: &[bool],
) -> Option<i64> {
    let clauses = clauses_in_state
        .iter()
        .map(|&in_state| clause_faces(in_state))
        .collect::<Vec<_>>();
    design_linked_topology_case(design_id, selector, links, &clauses, |_| {})
}

/// Face 70 of body 7 and face 80 of body 8, or face 99 outside the state
/// when `in_state` is false.
fn clause_faces(in_state: bool) -> &'static [&'static str] {
    if in_state {
        &["f3d:brep:entity#70", "f3d:brep:entity#80"]
    } else {
        &["f3d:brep:entity#99"]
    }
}

/// The design-linked fixture for an operand with one face clause for each
/// entry of `clauses`, which lists that clause's candidate faces, with `edit`
/// applied to the preceding-state topology.
fn design_linked_topology_case(
    design_id: &str,
    selector: u32,
    links: &[(i64, i64)],
    clauses: &[&[&str]],
    edit: impl FnOnce(&mut AsmHistoricalTopology),
) -> Option<i64> {
    design_linked_last_clause_case(design_id, selector, links, clauses, 301, edit)
}

/// `design_linked_topology_case` with `last_clause` as the Design reference of
/// the last clause. Every other clause names Design reference 301.
fn design_linked_last_clause_case(
    design_id: &str,
    selector: u32,
    links: &[(i64, i64)],
    clauses: &[&[&str]],
    last_clause: u64,
    edit: impl FnOnce(&mut AsmHistoricalTopology),
) -> Option<i64> {
    disputed_case(design_id, selector, links, clauses, last_clause, edit).0
}

/// The selected body of `design_linked_last_clause_case`, and the other body
/// that its link or its clauses name.
fn disputed_case(
    design_id: &str,
    selector: u32,
    links: &[(i64, i64)],
    clauses: &[&[&str]],
    last_clause: u64,
    edit: impl FnOnce(&mut AsmHistoricalTopology),
) -> (Option<i64>, Option<i64>) {
    let (slot, disputed, _) = charged_case(design_id, selector, links, clauses, last_clause, edit);
    (slot, disputed)
}

/// `disputed_case` with the codes of the losses that the binding charges.
fn charged_case(
    design_id: &str,
    selector: u32,
    links: &[(i64, i64)],
    clauses: &[&[&str]],
    last_clause: u64,
    edit: impl FnOnce(&mut AsmHistoricalTopology),
) -> (
    Option<i64>,
    Option<i64>,
    Vec<cadmpeg_ir::report::loss::LossKind>,
) {
    const CLAUSE_BYTES: u64 = 12;
    let relation = |owner_ref, member_refs| AsmHistoricalRelation {
        owner_ref,
        member_refs,
    };
    let (scope, _, mut operands, _) = body_recipe_history_fixture();
    let mut draft = operands.remove(0).into_draft();
    let first = draft.references[0].clone();
    draft.references = clauses
        .iter()
        .zip(0u64..)
        .map(|(&faces, ordinal)| {
            let mut reference = first.clone();
            reference.design_reference_offset += ordinal * CLAUSE_BYTES;
            reference.form_offset += ordinal * CLAUSE_BYTES;
            reference.candidate_faces = faces
                .iter()
                .map(|face| cadmpeg_ir::ids::FaceId::mint(*face).expect("identity grammar"))
                .collect();
            reference
        })
        .collect();
    if let Some(reference) = draft.references.last_mut() {
        reference.design_reference = last_clause;
    }
    let added = (u64::try_from(clauses.len()).unwrap() - 1) * CLAUSE_BYTES;
    draft.nested_record_index_offset += added;
    draft.asset_id_offset += added;
    draft.context_id_offset += added;
    operands.insert(
        0,
        crate::records::topology::body_recipe::DesignBodyRecipeOperand::try_new(draft).unwrap(),
    );
    let topology = AsmHistoricalTopology {
        bodies: vec![7, 8],
        regions: vec![71, 81],
        shells: vec![72, 82],
        faces: vec![70, 80],
        surfaces: vec![170, 180],
        body_regions: vec![relation(7, vec![71]), relation(8, vec![81])].into(),
        region_shells: vec![relation(71, vec![72]), relation(81, vec![82])].into(),
        shell_faces: vec![relation(72, vec![70]), relation(82, vec![80])].into(),
        shell_wire_edges: vec![relation(72, Vec::new()), relation(82, Vec::new())].into(),
        shell_free_vertices: vec![relation(72, Vec::new()), relation(82, Vec::new())].into(),
        face_loops: vec![relation(70, Vec::new()), relation(80, Vec::new())].into(),
        face_surfaces: vec![
            AsmHistoricalCarrierBinding {
                entity: 70,
                carrier: 170,
            },
            AsmHistoricalCarrierBinding {
                entity: 80,
                carrier: 180,
            },
        ]
        .into(),
        body_design_links: links
            .iter()
            .map(
                |&(body, design_reference)| crate::history_records::AsmHistoricalBodyDesignLink {
                    body,
                    design_id: "308".into(),
                    design_reference,
                    length_assumed: false,
                },
            )
            .collect(),
        ..AsmHistoricalTopology::default()
    };
    let mut preceding = topology.clone();
    edit(&mut preceding);
    let history = crate::test_support::history::history(
        "history".into(),
        0,
        None,
        false,
        vec![
            recipe_state(2, topology, Some(1)),
            recipe_state(1, preceding, None),
        ],
    );
    let recipe = crate::records::recipes::ConstructionRecipe {
        id: operands[0].recipe_id.clone(),
        byte_offset: 0,
        kind: crate::records::recipes::ConstructionRecipeKind::Body,
        design: Some(crate::records::recipes::ConstructionRecipeDesign {
            id: crate::records::identity::RecordedValue {
                value: design_id.into(),
                offset: 0,
            },
            selector: Some(crate::records::recipes::ConstructionRecipeSelector {
                value: selector,
                byte_offset: 0,
            }),
        }),
        recipe_index: 0,
        record_index: None,
    };
    let losses = bind_body_recipe_operand_history_candidates(
        &mut operands,
        std::slice::from_ref(&recipe),
        std::slice::from_ref(&scope),
        BindingHistories::Shared(std::slice::from_ref(&history)),
    )
    .unwrap();
    (
        operands[0].resolved_body_slot,
        operands[0].disputed_body_slot,
        losses.into_iter().map(|(_, loss)| loss.code).collect(),
    )
}

#[test]
fn a_body_operand_that_only_a_link_of_another_stated_length_names_is_charged() {
    let assume = |topology: &mut AsmHistoricalTopology| {
        topology.body_design_links = topology
            .body_design_links
            .iter()
            .cloned()
            .map(|mut link| {
                link.length_assumed = true;
                link
            })
            .collect();
    };
    let links = [(7, 5), (8, 6)];
    let both = clause_faces(true);
    assert_eq!(
        charged_case("308", 5, &links, &[both], 301, assume),
        (
            Some(7),
            None,
            vec![crate::loss::F3dLossCode::BodyLinkLengthAssumed.kind()]
        )
    );
    assert_eq!(
        charged_case("308", 5, &links, &[both], 301, |_| {}),
        (Some(7), None, Vec::new())
    );
    let own_face: &[&str] = &["f3d:brep:entity#70"];
    assert_eq!(
        charged_case("308", 5, &links, &[own_face], 301, assume),
        (Some(7), None, Vec::new())
    );
}

#[test]
fn a_body_recipe_selects_the_input_body_whose_last_design_link_it_stores() {
    let links = [(7, 5), (8, 6)];
    assert_eq!(design_linked_case("308", 6, &links, true), Some(8));
    assert_eq!(design_linked_case("308", 5, &links, true), Some(7));
}

#[test]
fn the_last_design_link_of_a_body_can_store_a_longer_design_id_than_its_first() {
    use cadmpeg_ir::attributes::{AttributeTarget, AttributeValue, SourceAttribute};

    let (_, _, _, _, mut body, _, _, _) = direct_body_fixture();
    body.id = cadmpeg_ir::ids::BodyId::mint("f3d:brep:body#4").unwrap();
    let group = |length, id: &str, reference| {
        [
            Some(AttributeValue::Integer(length)),
            Some(AttributeValue::String(id.into())),
            Some(AttributeValue::Integer(reference)),
            Some(AttributeValue::Integer(0)),
            Some(AttributeValue::Integer(0)),
        ]
    };
    let attribute = SourceAttribute {
        id: "f3d:brep:attribute#1".try_into().unwrap(),
        target: AttributeTarget::Body(body.id.clone()).into(),
        name: "ATTRIB_CUSTOM-attrib".into(),
        values: [
            Some(AttributeValue::String("generic_tag_attrib_def".into())),
            Some(AttributeValue::Integer(3)),
            Some(AttributeValue::Integer(3)),
            Some(AttributeValue::Integer(-1)),
            Some(AttributeValue::String("generic_tag_attrib_def ".into())),
            Some(AttributeValue::Integer(2)),
        ]
        .into_iter()
        .chain(group(3, "307", 8))
        .chain(group(4, "1092", 7))
        .collect(),
    };
    let brep = cadmpeg_asm::brep::AsmBrep {
        bodies: vec![body],
        attributes: vec![attribute],
        ..Default::default()
    };
    let topology = crate::history::topology_rows::historical_topology(&brep)
        .unwrap()
        .unwrap();
    assert_eq!(
        topology
            .body_design_links
            .iter()
            .map(|link| (link.body, link.design_id.as_str(), link.design_reference))
            .collect::<Vec<_>>(),
        [(4, "1092", 7)]
    );
}

#[test]
fn body_recipes_resolve_design_link_307_8_before_body_deletion() {
    use crate::records::feature::scope::{DesignFeatureKind, DesignParameterScope};
    use crate::records::recipes::{
        ConstructionRecipe, ConstructionRecipeDesign, ConstructionRecipeKind,
        ConstructionRecipeSelector,
    };
    use cadmpeg_ir::attributes::{AttributeTarget, AttributeValue, SourceAttribute};

    let (fixture_scope, mut history, operands, _) = body_recipe_history_fixture();
    let (_, _, _, _, mut body, _, _, _) = direct_body_fixture();
    body.id = cadmpeg_ir::ids::BodyId::mint("f3d:brep:body#4").unwrap();
    let attribute = SourceAttribute {
        id: "f3d:brep:attribute#1".try_into().unwrap(),
        target: AttributeTarget::Body(body.id.clone()).into(),
        name: "ATTRIB_CUSTOM-attrib".into(),
        values: vec![
            Some(AttributeValue::String("generic_tag_attrib_def".into())),
            Some(AttributeValue::Integer(3)),
            Some(AttributeValue::Integer(3)),
            Some(AttributeValue::Integer(-1)),
            Some(AttributeValue::String("generic_tag_attrib_def ".into())),
            Some(AttributeValue::Integer(1)),
            Some(AttributeValue::Integer(3)),
            Some(AttributeValue::String("307".into())),
            Some(AttributeValue::Integer(8)),
            Some(AttributeValue::Integer(0)),
            Some(AttributeValue::Integer(0)),
        ],
    };
    let brep = cadmpeg_asm::brep::AsmBrep {
        bodies: vec![body],
        attributes: vec![attribute],
        ..Default::default()
    };
    let tagged = crate::history::topology_rows::historical_topology(&brep)
        .unwrap()
        .unwrap();
    crate::test_support::history::edit(&mut history, 1, |topology, _| {
        topology.body_design_links = tagged.body_design_links;
    });
    crate::test_support::history::edit(&mut history, 0, |topology, _| {
        topology.bodies.retain(|body| *body != 4);
        topology.regions.retain(|region| *region != 5);
        topology.shells.retain(|shell| *shell != 6);
        topology.faces.retain(|face| *face != 20);
        topology.surfaces.retain(|surface| *surface != 200);
        topology.body_regions.retain(|row| row.owner_ref != 4);
        topology.region_shells.retain(|row| row.owner_ref != 5);
        topology.shell_faces.retain(|row| row.owner_ref != 6);
        topology.shell_wire_edges.retain(|row| row.owner_ref != 6);
        topology
            .shell_free_vertices
            .retain(|row| row.owner_ref != 6);
        topology.face_loops.retain(|row| row.owner_ref != 20);
        topology.face_surfaces.retain(|row| row.entity != 20);
    });
    let current = &history.states()[0];
    assert_eq!(history.topology(current).unwrap().bodies, [1]);
    assert_eq!(history.topology(current).unwrap().faces, [10, 11, 12]);
    assert_eq!(
        current.transition.as_ref().unwrap().topology.bodies.deleted,
        [4]
    );
    let recipe = ConstructionRecipe {
        id: operands[0].recipe_id.clone(),
        byte_offset: 0,
        kind: ConstructionRecipeKind::Body,
        design: Some(ConstructionRecipeDesign {
            id: crate::records::identity::RecordedValue {
                value: "307".into(),
                offset: 0,
            },
            selector: Some(ConstructionRecipeSelector {
                value: 8,
                byte_offset: 0,
            }),
        }),
        recipe_index: 0,
        record_index: None,
    };
    for kind in [
        DesignFeatureKind::Mirror,
        DesignFeatureKind::RemoveBody,
        DesignFeatureKind::Extrude,
    ] {
        let mut scope = DesignParameterScope::empty(&fixture_scope.id, kind, 10);
        scope
            .try_edit(|draft| draft.history_state_id = Some(2))
            .unwrap();
        let mut operands = operands.clone();
        for reference in operands[0].reference_bindings_mut() {
            *reference.candidate_faces = [10, 20]
                .map(|slot| {
                    cadmpeg_ir::ids::FaceId::mint(format!("f3d:brep:entity#{slot}")).unwrap()
                })
                .to_vec();
        }
        bind_body_recipe_operand_history_candidates(
            &mut operands,
            std::slice::from_ref(&recipe),
            std::slice::from_ref(&scope),
            BindingHistories::Shared(std::slice::from_ref(&history)),
        )
        .unwrap();
        assert_eq!(operands[0].references()[0].preceding_body_slots, [1, 4]);
        assert_eq!(operands[0].resolved_body_state_id, Some(1));
        assert_eq!(operands[0].resolved_body_slot, Some(4));
        assert_eq!(operands[0].resolved_body_face_slots, [20]);
    }
}

#[test]
fn a_body_recipe_design_link_shared_by_two_bodies_or_by_none_selects_no_body() {
    assert_eq!(design_linked_case("308", 6, &[(7, 6), (8, 6)], true), None);
    assert_eq!(design_linked_case("308", 7, &[(7, 5), (8, 6)], true), None);
    assert_eq!(design_linked_case("301", 6, &[(7, 5), (8, 6)], true), None);
}

#[test]
fn body_recipes_with_equal_face_clauses_select_the_bodies_their_design_links_name() {
    let links = [(7, 5), (8, 6)];
    for clauses in [[true, false], [false, true]] {
        assert_eq!(
            design_linked_clauses_case("308", 5, &links, &clauses),
            Some(7)
        );
        assert_eq!(
            design_linked_clauses_case("308", 6, &links, &clauses),
            Some(8)
        );
    }
}

#[test]
fn a_body_recipe_selects_its_design_linked_body_in_a_state_with_an_unreadable_body_closure() {
    let links = [(7, 5), (8, 6)];
    for clauses in [
        [clause_faces(true), clause_faces(false)],
        [clause_faces(false), clause_faces(false)],
    ] {
        assert_eq!(
            design_linked_topology_case("308", 6, &links, &clauses, |topology| {
                topology.body_regions.retain(|row| row.owner_ref != 7);
            }),
            Some(8)
        );
    }
}

#[test]
fn a_body_recipe_whose_faces_were_renumbered_selects_its_design_linked_body() {
    let links = [(7, 5), (8, 6)];
    assert_eq!(design_linked_case("308", 6, &links, false), Some(8));
    assert_eq!(design_linked_case("308", 5, &links, false), Some(7));
    assert_eq!(design_linked_case("308", 6, &[(7, 6), (8, 6)], false), None);
}

#[test]
fn a_body_recipe_whose_face_clauses_name_no_face_of_a_body_selects_its_design_linked_body() {
    let links = [(7, 5), (8, 6)];
    assert_eq!(
        design_linked_topology_case("308", 6, &links, &[&[], &[]], |_| {}),
        Some(8)
    );
    assert_eq!(
        design_linked_topology_case("308", 6, &links, &[&["f3d:brep:entity#90"]], |topology| {
            topology.faces.push(90);
        }),
        Some(8)
    );
    assert_eq!(
        design_linked_topology_case("308", 6, &[(7, 6), (8, 6)], &[&[], &[]], |_| {}),
        None
    );
}

#[test]
fn the_design_link_of_the_last_clause_selects_the_body_before_the_face_clauses() {
    // Body 7 holds face 70. A later join gives that face the tags of body 8.
    let links = [(7, 5), (8, 7)];
    let case = |design_id, selector, last_clause| {
        disputed_case(
            design_id,
            selector,
            &links,
            &[&["f3d:brep:entity#70"], &["f3d:brep:entity#70"]],
            last_clause,
            |_| {},
        )
    };
    assert_eq!(case("308", 7, 308), (Some(8), Some(7)));
    assert_eq!(case("308", 5, 308), (Some(7), None));
    // No body stores the recipe's pair, so the clauses select the body.
    assert_eq!(case("312", 7, 312), (Some(7), None));
}

#[test]
fn the_design_link_of_an_earlier_clause_does_not_replace_the_body_of_the_face_clauses() {
    let links = [(7, 5), (8, 7)];
    let case = |clauses: &[&[&str]]| disputed_case("308", 7, &links, clauses, 319, |_| {});
    let first: &[&str] = &["f3d:brep:entity#70"];
    assert_eq!(case(&[first, first]), (Some(7), Some(8)));
    // The clauses reach both bodies, so the link selects the body.
    assert_eq!(
        case(&[&["f3d:brep:entity#70", "f3d:brep:entity#80"]]),
        (Some(8), None)
    );
}

#[test]
fn body_recipe_intersects_populated_clauses_when_vacuous_clauses_are_absent_from_state() {
    let links = [(7, 5), (8, 5)];
    assert_eq!(
        design_linked_topology_case(
            "308",
            5,
            &links,
            &[&["f3d:brep:entity#70"], &[], &["f3d:brep:entity#99"]],
            |_| {}
        ),
        Some(7)
    );
    // Negative: disagreeing populated clauses leave the slot unresolved even with vacuous clauses.
    assert_eq!(
        design_linked_topology_case(
            "308",
            5,
            &links,
            &[&["f3d:brep:entity#70"], &["f3d:brep:entity#80"], &[]],
            |_| {}
        ),
        None
    );
    // Negative: a face present in the preceding state whose body closure is unreadable stays unresolved.
    assert_eq!(
        design_linked_topology_case(
            "308",
            5,
            &links,
            &[&["f3d:brep:entity#70"], &["f3d:brep:entity#80"]],
            |topology| {
                topology.body_regions.retain(|row| row.owner_ref != 7);
            }
        ),
        None
    );
}
