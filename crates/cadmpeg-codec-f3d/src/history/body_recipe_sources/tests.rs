// SPDX-License-Identifier: Apache-2.0

use super::bind;
use crate::design::scope_members::Operands;
use crate::history::body_recipe_operands::bind_body_recipe_operand_history_candidates;
use crate::loss::F3dLossCode;
use crate::test_support::history::{
    component_context, delta_state, drafted_histories, history, history_scope,
};
use cadmpeg_f3d_native::history_records::{
    AsmDeltaState, AsmHistoricalBodyDesignLink, AsmHistoricalTopology, AsmHistory,
};
use cadmpeg_f3d_native::records::feature::scope::{DesignFeatureKind, DesignParameterScope};
use cadmpeg_f3d_native::records::identity::RecordedValue;
use cadmpeg_f3d_native::records::recipes::{
    ConstructionRecipe, ConstructionRecipeDesign, ConstructionRecipeKind,
    ConstructionRecipeSelector, DesignComponentNamingSpace,
};
use cadmpeg_f3d_native::records::topology::body_recipe::{
    DesignBodyRecipeOperand, DesignBodyRecipeOperandDraft, DesignBodyRecipeReference,
    DesignOperandOwner,
};
use cadmpeg_f3d_native::records::topology::construction::{
    DesignConstructionOperandGroup, DesignConstructionOperandRole,
};
use cadmpeg_f3d_native::records::topology::extrude_selection::DesignOperandRole;
use cadmpeg_ir::ids::FaceId;
use cadmpeg_ir::report::loss::LossNote;

const STREAM: &str = "f3d:Design/BulkStream.dat";
const SLOT: i64 = 7;
const FIRST: &str = "first.smbh";
const SECOND: &str = "second.smbh";

fn history_id(source: &str) -> String {
    format!("f3d:asset/Breps.BlobParts/BREP.{source}:asm-history#1")
}

/// A history with the state pair 2 -> 9, whose body with `SLOT` the Design
/// entity `design_id` made.
fn linked_history(source: &str, design_id: &str) -> AsmHistory {
    history_of(source, [(SLOT, design_id); 2])
}

/// As [`linked_history`], with another body in the state 9.
fn relinked_history(source: &str, design_id: &str) -> AsmHistory {
    history_of(source, [(SLOT + 1, design_id), (SLOT, design_id)])
}

/// The one body of the state 9 and that of the state 2, each with the Design
/// entity that made it.
fn history_of(source: &str, bodies: [(i64, &str); 2]) -> AsmHistory {
    history_with(source, bodies, false)
}

fn history_with(source: &str, bodies: [(i64, &str); 2], length_assumed: bool) -> AsmHistory {
    let id = history_id(source);
    let states = [(9, Some(2), bodies[0]), (2, None, bodies[1])].map(
        |(state_id, previous, (body, design_id))| {
            (
                AsmDeltaState {
                    next_ref: previous,
                    ..delta_state(format!("{id}:asm-delta-state#{state_id}"), &id, state_id)
                },
                Some(AsmHistoricalTopology {
                    bodies: vec![body].into(),
                    body_design_links: vec![AsmHistoricalBodyDesignLink {
                        body,
                        design_id: design_id.into(),
                        design_reference: 8,
                        length_assumed,
                        earlier: Vec::new(),
                    }]
                    .into(),
                    ..AsmHistoricalTopology::default()
                }),
                Vec::new(),
            )
        },
    );
    history(id.clone(), 0, None, false, states.into())
}

fn recipe(design_id: &str) -> ConstructionRecipe {
    ConstructionRecipe {
        id: format!("{STREAM}:construction-recipe#{design_id}"),
        byte_offset: 0,
        kind: ConstructionRecipeKind::Body,
        design: Some(ConstructionRecipeDesign {
            id: RecordedValue {
                value: design_id.into(),
                offset: 0,
            },
            selector: Some(ConstructionRecipeSelector {
                value: 8,
                byte_offset: 0,
            }),
        }),
        recipe_index: 0,
        record_index: None,
    }
}

fn operand(scope: u32, record: u32, design_id: &str, source: &str) -> DesignBodyRecipeOperand {
    let face = FaceId::mint(format!("f3d:brep/{source}/brep:entity#1")).unwrap();
    DesignBodyRecipeOperand::try_new(DesignBodyRecipeOperandDraft {
        references: vec![DesignBodyRecipeReference {
            candidate_faces: vec![face],
            ..crate::design::test_support::body_recipe_reference(1, 4)
        }],
        recipe_id: format!("{STREAM}:construction-recipe#{design_id}"),
        ..crate::design::test_support::body_recipe_operand_draft(STREAM, scope, record)
    })
    .unwrap()
}

fn scope(record: u32, states: Option<(i64, i64)>) -> DesignParameterScope {
    history_scope(
        &format!("{STREAM}:design-parameter-scope#{record}"),
        DesignFeatureKind::SurfaceStitch,
        record,
        states.map(|(state, _)| state),
        states.map(|(_, previous)| previous),
    )
}

/// The body slot and the BREP source of each operand, where the history of
/// `bound` is that of every scope, or that of no scope is known.
fn sources_in(
    naming_spaces: &[DesignComponentNamingSpace],
    operands: &[DesignBodyRecipeOperand],
    histories: &[AsmHistory],
    bound: Option<&str>,
) -> Vec<(Option<i64>, Option<String>)> {
    let recipes = [recipe("1018"), recipe("2036")];
    let scopes = [scope(100, Some((9, 2))), scope(200, None)];
    let scope_histories = drafted_histories(
        scopes
            .iter()
            .filter_map(|scope| Some((scope.id.clone(), history_id(bound?)))),
    );
    let mut operands = operands.to_vec();
    bind_body_recipe_operand_history_candidates(
        &mut operands,
        &recipes,
        &scopes,
        naming_spaces,
        histories,
    );
    bind(
        &mut operands,
        &recipes,
        &scopes,
        naming_spaces,
        histories,
        &scope_histories,
    );
    operands
        .into_iter()
        .map(|operand| (operand.resolved_body_slot, operand.resolved_brep_source))
        .collect()
}

fn sources(
    operands: &[DesignBodyRecipeOperand],
    histories: &[AsmHistory],
    bound: &str,
) -> Vec<(Option<i64>, Option<String>)> {
    sources_in(&[], operands, histories, Some(bound))
}

/// The result of the feature lies in one stream, and so do the faces that both
/// recipes find in the final model.
#[test]
fn an_operand_reads_the_history_of_its_component_where_its_faces_lie_in_the_result() {
    let contexts = [
        "11111111-1111-1111-1111-111111111111",
        "22222222-2222-2222-2222-222222222222",
    ];
    let naming_spaces = [
        component_context(STREAM, contexts[0], "BREP.first.smbh"),
        component_context(STREAM, contexts[1], "BREP.second.smbh"),
    ];
    let histories = [
        linked_history(FIRST, "1018"),
        linked_history(SECOND, "2036"),
    ];
    let mut operands = [
        operand(100, 120, "1018", FIRST),
        operand(100, 140, "2036", FIRST),
        operand(200, 160, "2036", FIRST),
    ];
    for (operand, context) in operands.iter_mut().zip([0, 1, 1]) {
        operand.context_id = contexts[context].to_owned().try_into().unwrap();
    }
    let second = (Some(SLOT), Some(SECOND.to_owned()));
    assert_eq!(
        sources_in(&naming_spaces, &operands, &histories, Some(FIRST)),
        [(Some(SLOT), None), second.clone(), second]
    );
}

#[test]
fn an_operand_keeps_the_history_that_its_faces_select_beside_that_of_its_scope() {
    let histories = [
        linked_history(FIRST, "1018"),
        linked_history(SECOND, "2036"),
    ];
    let operands = [
        operand(100, 120, "1018", FIRST),
        operand(100, 140, "2036", SECOND),
    ];
    assert_eq!(
        sources(&operands, &histories, FIRST),
        [(Some(SLOT), None), (Some(SLOT), Some(SECOND.to_owned()))]
    );
    assert_eq!(
        sources(&operands, &histories, SECOND),
        [(Some(SLOT), Some(FIRST.to_owned())), (Some(SLOT), None)]
    );
}

#[test]
fn an_operand_names_its_stream_where_the_history_of_its_scope_is_not_known() {
    let histories = [
        linked_history(FIRST, "1018"),
        linked_history(SECOND, "2036"),
    ];
    let operands = [
        operand(100, 120, "1018", FIRST),
        operand(100, 140, "2036", SECOND),
        operand(200, 160, "2036", SECOND),
    ];
    assert_eq!(
        sources_in(&[], &operands, &histories, None),
        [FIRST, SECOND, SECOND].map(|source| (Some(SLOT), Some(source.to_owned())))
    );
}

#[test]
fn an_operand_of_the_only_history_of_its_document_states_no_source() {
    let mut stated = operand(100, 120, "1018", FIRST);
    stated.resolved_brep_source = Some(SECOND.to_owned());
    let own = linked_history(FIRST, "1018");
    let mut foreign = linked_history(SECOND, "2036");
    foreign.id = foreign.id.replacen("f3d:", "f3d:member@", 1);
    for histories in [vec![own.clone()], vec![own, foreign]] {
        for bound in [Some(FIRST), None] {
            assert_eq!(
                sources_in(&[], std::slice::from_ref(&stated), &histories, bound),
                [(Some(SLOT), None)]
            );
        }
    }
}

#[test]
fn an_operand_without_a_state_keeps_the_one_history_of_the_operands_with_its_recipe() {
    let read = |histories: &[AsmHistory], stated: &[&str]| {
        let mut operands = stated
            .iter()
            .zip(120..)
            .map(|(source, record)| operand(100, record * 10, "2036", source))
            .collect::<Vec<_>>();
        operands.push(operand(200, 4000, "2036", SECOND));
        sources(&operands, histories, FIRST).pop().unwrap()
    };
    let histories = [
        linked_history(FIRST, "1018"),
        linked_history(SECOND, "2036"),
    ];
    assert_eq!(
        read(&histories, &[SECOND]),
        (Some(SLOT), Some(SECOND.to_owned()))
    );
    let shared = [
        linked_history(FIRST, "2036"),
        linked_history(SECOND, "2036"),
    ];
    assert_eq!(read(&shared, &[FIRST, SECOND]), (Some(SLOT), None));
}

/// The group keeps a selection without entities, so that a limit is the body
/// and not one candidate face of its recipe.
#[test]
fn a_body_of_another_stream_gives_no_faces_of_the_state_of_its_feature() {
    let group =
        DesignConstructionOperandGroup::try_from(crate::design::test_support::operand_group_draft(
            format!("{STREAM}:group#110"),
            100,
            110,
            crate::design::test_support::located_members(&[120], 0),
            DesignConstructionOperandRole::Other(DesignOperandRole::BODIES_A),
        ))
        .unwrap();
    let faces = |known: bool, source: Option<&str>, faces: &[i64]| {
        let mut operand = operand(100, 120, "1018", FIRST);
        operand.owner = DesignOperandOwner::Group {
            group_record_index: 110,
            group_member_ordinal: 0,
        };
        operand.resolved_body_state_id = Some(2);
        operand.resolved_body_slot = Some(SLOT);
        operand.resolved_body_face_slots = faces.to_vec();
        operand.resolved_brep_source = source.map(str::to_owned);
        let scope = scope(100, Some((9, 2)));
        crate::design::face_resolve::body_recipe_faces(
            &scope,
            known,
            &group,
            &Operands::of(&[operand]),
        )
    };
    let held = Some((2, vec![11, 12]));
    assert_eq!(faces(true, None, &[11, 12]), held);
    assert_eq!(faces(false, Some(SECOND), &[11, 12]), held);
    assert_eq!(faces(true, Some(SECOND), &[11, 12]), Some((2, Vec::new())));
    assert_eq!(faces(true, Some(SECOND), &[11]), None);
}

/// An operand of the second component that a scope of the first selects in the
/// state 9, and its copy in a scope without a state. A third scope stores
/// `states`. `bound` holds the known histories of the three scopes.
fn bound_in_components(
    histories: &[AsmHistory],
    states: Option<(i64, i64)>,
    bound: [Option<&str>; 3],
) -> ([DesignBodyRecipeOperand; 2], Vec<LossNote>) {
    let context = "22222222-2222-2222-2222-222222222222";
    let naming_spaces = [component_context(STREAM, context, "BREP.second.smbh")];
    let recipes = [recipe("2036")];
    let mut scopes = [
        scope(100, Some((9, 2))),
        scope(200, None),
        scope(300, states),
    ];
    scopes[0].identity_history = Some(FIRST.to_owned());
    let scope_histories = drafted_histories(
        scopes
            .iter()
            .zip(bound)
            .filter_map(|(scope, source)| Some((scope.id.clone(), history_id(source?)))),
    );
    let mut operands = [(100, 140), (200, 160)].map(|(scope, record)| {
        let mut operand = operand(scope, record, "2036", SECOND);
        operand.context_id = context.to_owned().try_into().unwrap();
        operand
    });
    bind_body_recipe_operand_history_candidates(
        &mut operands,
        &recipes,
        &scopes,
        &naming_spaces,
        histories,
    );
    let losses = bind(
        &mut operands,
        &recipes,
        &scopes,
        &naming_spaces,
        histories,
        &scope_histories,
    );
    (operands, losses)
}

fn in_components(histories: &[AsmHistory], states: Option<(i64, i64)>) -> DesignBodyRecipeOperand {
    let ([held, _], losses) =
        bound_in_components(histories, states, [Some(FIRST), Some(FIRST), Some(SECOND)]);
    assert!(losses.is_empty(), "{losses:?}");
    held
}

#[test]
fn the_component_of_an_operand_stands_before_the_history_of_its_scope() {
    let histories = [
        linked_history(FIRST, "1018"),
        linked_history(SECOND, "2036"),
    ];
    let held = in_components(&histories, None);
    assert_eq!(held.resolved_body_slot, Some(SLOT));
    assert_eq!(held.resolved_brep_source.as_deref(), Some(SECOND));
}

/// A step of the other component commits the state with this number there.
#[test]
fn an_operand_reads_no_state_that_another_scope_commits() {
    let histories = [
        linked_history(FIRST, "1018"),
        linked_history(SECOND, "2036"),
    ];
    let held = in_components(&histories, Some((9, 2)));
    assert_eq!(held.resolved_body_slot, Some(SLOT));
    assert_eq!(held.resolved_brep_source.as_deref(), Some(SECOND));

    let histories = [
        linked_history(FIRST, "1018"),
        relinked_history(SECOND, "2036"),
    ];
    let held = in_components(&histories, Some((9, 2)));
    assert_eq!(held.resolved_body_slot, None);
    assert_eq!(held.resolved_brep_source, None);
}

/// The body link of the second history stores another length than that of its
/// Design id.
#[test]
fn a_link_with_an_assumed_length_keeps_its_body_and_charges_the_length() {
    let assumed = |bodies| {
        [
            linked_history(FIRST, "1018"),
            history_with(SECOND, bodies, true),
        ]
    };
    let same = assumed([(SLOT, "2036"); 2]);
    let other = assumed([(SLOT + 1, "2036"), (SLOT, "4711")]);
    for (histories, slot) in [(same, SLOT), (other, SLOT + 1)] {
        let (operands, losses) = bound_in_components(
            &histories,
            Some((9, 2)),
            [Some(FIRST), Some(FIRST), Some(SECOND)],
        );
        for operand in &operands {
            assert_eq!(operand.resolved_body_slot, Some(slot));
            assert_eq!(operand.resolved_brep_source.as_deref(), Some(SECOND));
        }
        let codes = losses.iter().map(|loss| &loss.code).collect::<Vec<_>>();
        let length = F3dLossCode::BodyLinkLengthAssumed.kind();
        assert_eq!(codes, [&length, &length]);
    }
}

/// The scope 300 can commit the state 9 of the second history, and its history
/// or that of the scope 100 is not known.
#[test]
fn a_state_that_a_scope_of_an_unknown_history_can_commit_is_assumed() {
    let read_in = |second: AsmHistory, states: (i64, i64), bound| {
        let histories = [linked_history(FIRST, "1018"), second];
        let (operands, losses) = bound_in_components(&histories, Some(states), bound);
        for loss in &losses {
            assert_eq!(
                loss.code,
                F3dLossCode::HistoricalBodyRecipeHistoryInferred.kind()
            );
        }
        let slots = operands.map(|operand| {
            assert_eq!(operand.resolved_brep_source.as_deref(), Some(SECOND));
            operand.resolved_body_slot
        });
        (slots, losses.len())
    };
    let read = |second, states| read_in(second, states, [Some(FIRST), Some(FIRST), None]);
    let later = history_of(SECOND, [(SLOT + 1, "2036"), (SLOT, "4711")]);
    assert_eq!(read(later, (9, 2)), ([Some(SLOT + 1); 2], 1));
    let several = relinked_history(SECOND, "2036");
    assert_eq!(read(several.clone(), (9, 2)), ([Some(SLOT); 2], 1));
    let own_unknown = [None, Some(FIRST), Some(SECOND)];
    assert_eq!(
        read_in(several.clone(), (9, 2), own_unknown),
        ([Some(SLOT); 2], 1)
    );
    assert_eq!(read(several, (9, 5)), ([Some(SLOT); 2], 0));
    let one = linked_history(SECOND, "2036");
    assert_eq!(read(one, (9, 2)), ([Some(SLOT); 2], 0));
}
