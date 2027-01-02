// SPDX-License-Identifier: Apache-2.0
//! Unit tests for `head_consumed` body-tail matching, multi-node operand
//! tails, and `Standard` `Combine` tail fallback.

use crate::design::scope_histories::ScopeHistories;
use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_ir::design::feature::{FeatureOperation, OperationFamily};
use cadmpeg_ir::design::ops::body::ReverseBodies;
use cadmpeg_ir::design::options::{Boolean, SolidOutput, Targets};
use cadmpeg_ir::design::refs::EntityRef;
use cadmpeg_ir::design::selection::SetSelection;
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::ids::{BodyId, ProductDefinitionId};
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::Exactness;

use super::tail_bodies::{
    body_ref, delete_bodies, held_topology, history, history_of_states, pair_wire, resolve_removal,
    scope_feature, tail_document, with_states, CREATOR, HISTORY,
};
use super::{base_ir, body_recipe, feature, resolve_with_head_consumed, Inputs};
use crate::design::decode::body_reference_tails::TailBodyNodes;
use crate::design_v11::body::tests::{group, picks, scope_at, Document, SCOPE, STREAM};
use crate::design_v11::exactness::Mark;
use crate::loss::F3dLossCode;
use cadmpeg_f3d_native::records::bodies::{DesignBodyBinding, DesignBodyBindingWire};
use cadmpeg_f3d_native::records::feature::combine::{
    BooleanKind, DesignCombineBodyNode, DesignCombineBodySelection, DesignCombineDestination,
    DesignCombineForm, DesignCombineOperation, DesignCombineTools,
};
use cadmpeg_f3d_native::records::feature::scope::{
    DesignFeatureKind, DesignParameterScope, DesignScopePayloadMut,
};
use cadmpeg_f3d_native::records::topology::body_recipe::DesignComponentBody;
use cadmpeg_f3d_native::records::topology::extrude_selection::DesignOperandRole;

fn history_only_pair(
    ordinal: u64,
    suffix: u64,
    asm_body_key: u64,
    blob_name: &str,
) -> DesignBodyBinding {
    DesignBodyBinding::try_from(DesignBodyBindingWire {
        history_only: true,
        asm_body_key,
        blob_name: blob_name.into(),
        ..pair_wire(ordinal, suffix)
    })
    .unwrap()
}

fn removal_ir(
    creator: &DesignParameterScope,
    consumer: &DesignParameterScope,
    operation: FeatureOperation,
) -> (CadIr, ProductDefinitionId) {
    let creator_id = crate::record_ids::neutral_feature_id(creator);
    let features = vec![
        scope_feature(
            creator,
            FeatureOperation::unresolved(OperationFamily::Extrude),
        ),
        scope_feature(consumer, operation),
    ];
    base_ir(
        features,
        Some((
            &creator_id,
            held_topology(&["f3d:brep:entity#5", "f3d:brep:entity#6"]),
        )),
    )
}

#[track_caller]
fn assert_bound(
    bodies: &SetSelection,
    expected: Vec<EntityRef>,
    marks: &[Mark],
    losses: &[LossNote],
) {
    assert_eq!(picks(bodies)[0].resolved, Some(expected));
    assert!(losses.is_empty(), "{losses:?}");
    assert!(marks
        .iter()
        .any(|mark| mark.field.ends_with(".resolved") && mark.exactness == Exactness::Derived));
}

#[track_caller]
fn assert_unbound(bodies: &SetSelection, losses: &[LossNote]) {
    assert_eq!(picks(bodies)[0].resolved, None);
    assert!(losses
        .iter()
        .any(|loss| loss.code == F3dLossCode::FeatureBodyTailUnbound.kind()));
}

fn history_only_multi_body_insertion(two_histories: bool) {
    let creator = with_states(scope_at(DesignFeatureKind::Split, CREATOR), 1, 0);
    let consumer = with_states(scope_at(DesignFeatureKind::RemoveBody, SCOPE), 2, 1);
    let mut document = tail_document(&consumer, &creator, &[(31, 7)]);
    document.records.design_body_bindings = vec![history_only_pair(0, 7, 42, "BREP.a.smbh")];
    let operation = document.stated().operation;
    let (mut ir, scope_def) = removal_ir(&creator, &consumer, operation);
    let mut records = document.records;
    records.histories.push(history(&[], &[5, 6]));
    let scope_histories = if two_histories {
        let mut other = history(&[], &[7]);
        other.id = "f3d:asset/Breps.BlobParts/BREP.b.smbh:asm-history#1".to_owned();
        records.histories.push(other);
        ScopeHistories::default()
    } else {
        crate::test_support::history::settled_histories([
            (creator.id.clone(), HISTORY.to_owned()),
            (consumer.id.clone(), HISTORY.to_owned()),
        ])
    };
    let head_consumed = BTreeMap::from([(
        ("BREP.a.smbh".to_owned(), 42),
        BodyId::mint("f3d:brep:entity#6").unwrap(),
    )]);
    let (marks, losses) = resolve_removal(
        &mut ir,
        &records,
        &scope_def,
        &document.body_tails,
        &scope_histories,
        &head_consumed,
    );
    let bodies = delete_bodies(ir.design.features.last().unwrap());
    assert_bound(bodies, body_ref(6), &marks, &losses);
}

#[test]
fn history_only_pair_binds_multi_body_insertion_via_head_consumed() {
    history_only_multi_body_insertion(false);
}

#[test]
fn the_blob_of_a_history_only_pair_selects_one_of_two_histories_with_equal_states() {
    history_only_multi_body_insertion(true);
}

#[test]
fn history_only_head_consumed_rejects_wrong_blob_and_disagreement() {
    for (head_blob, head_body, inserted) in [
        ("BREP.other.smbh", "f3d:brep:entity#6", &[5, 6][..]),
        ("BREP.a.smbh", "f3d:brep:entity#5", &[6][..]),
    ] {
        let creator = with_states(scope_at(DesignFeatureKind::Split, CREATOR), 1, 0);
        let consumer = with_states(scope_at(DesignFeatureKind::RemoveBody, SCOPE), 2, 1);
        let mut document = tail_document(&consumer, &creator, &[(31, 7)]);
        document.records.design_body_bindings = vec![history_only_pair(0, 7, 42, "BREP.a.smbh")];
        let operation = document.stated().operation;
        let (mut ir, scope_def) = removal_ir(&creator, &consumer, operation);
        let mut records = document.records;
        records.histories.push(history(&[], inserted));
        let scope_histories = crate::test_support::history::settled_histories([
            (creator.id.clone(), HISTORY.to_owned()),
            (consumer.id.clone(), HISTORY.to_owned()),
        ]);
        let head_consumed =
            BTreeMap::from([((head_blob.to_owned(), 42), BodyId::mint(head_body).unwrap())]);
        let (_, losses) = resolve_removal(
            &mut ir,
            &records,
            &scope_def,
            &document.body_tails,
            &scope_histories,
            &head_consumed,
        );
        let bodies = delete_bodies(ir.design.features.last().unwrap());
        assert_unbound(bodies, &losses);
    }
}

/// A join `Extrude` that takes its targets from the operand record 21.
fn join_of_record_21() -> FeatureOperation {
    join(crate::design_v11::read::record(21))
}

fn join(targets: SetSelection) -> FeatureOperation {
    FeatureOperation::Extrude(Box::new(cadmpeg_ir::design::ops::swept::Extrude::new(
        crate::design_v11::selections::unread(),
        SolidOutput {
            boolean: Some(Boolean::Apply {
                op: cadmpeg_ir::design::options::BooleanOp::Join,
                targets: Some(Targets::Selected(targets)),
            }),
            ..SolidOutput::new()
        },
    )))
}

/// The bodies of the target pick of the last feature, a join `Extrude`.
fn join_targets(ir: &CadIr) -> Option<Vec<EntityRef>> {
    let FeatureOperation::Extrude(extrude) =
        &ir.design.features.last().unwrap().definition.operation
    else {
        panic!("expected Extrude");
    };
    let Some(Boolean::Apply {
        targets: Some(Targets::Selected(selection)),
        ..
    }) = &extrude.output.boolean
    else {
        panic!("expected selected targets");
    };
    picks(selection)[0].resolved.clone()
}

#[test]
fn multi_node_operand_tail_binds_all_or_nothing() {
    let run = |held_ids: &[&str], nodes: Vec<DesignCombineBodyNode>| {
        let creator = with_states(scope_at(DesignFeatureKind::Split, CREATOR), 1, 0);
        let consumer = with_states(scope_at(DesignFeatureKind::Extrude, SCOPE), 2, 1);
        let mut document = Document::new([consumer.clone(), creator.clone()]).groups([group(
            0,
            100,
            &[21],
            DesignOperandRole::BODIES_A,
        )]);
        document.body_tails = vec![TailBodyNodes {
            tail_id: format!("{STREAM}:design-body-reference-tail#21"),
            tail_record_index: 21,
            nodes,
        }];
        document.records.design_body_bindings = vec![
            history_only_pair(0, 7, 41, "BREP.a.smbh"),
            history_only_pair(1, 8, 42, "BREP.a.smbh"),
        ];
        let operation = join_of_record_21();
        let creator_id = crate::record_ids::neutral_feature_id(&creator);
        let features = vec![
            feature(
                creator_id.as_str(),
                Some(&creator.id),
                FeatureOperation::unresolved(OperationFamily::Extrude),
            ),
            feature(
                crate::record_ids::neutral_feature_id(&consumer).as_str(),
                Some(&consumer.id),
                operation,
            ),
        ];
        let (mut ir, scope_def) = base_ir(features, Some((&creator_id, held_topology(held_ids))));
        let mut records = document.records;
        records.histories.push(history(&[], &[5, 6]));
        let scope_histories = crate::test_support::history::settled_histories([
            (creator.id.clone(), HISTORY.to_owned()),
            (consumer.id.clone(), HISTORY.to_owned()),
        ]);
        let head_consumed = BTreeMap::from([
            (
                ("BREP.a.smbh".to_owned(), 41),
                BodyId::mint("f3d:brep:entity#5").unwrap(),
            ),
            (
                ("BREP.a.smbh".to_owned(), 42),
                BodyId::mint("f3d:brep:entity#6").unwrap(),
            ),
        ]);
        resolve_with_head_consumed(
            &mut ir,
            &records,
            &scope_def,
            &Inputs {
                scope_histories: &scope_histories,
                body_tails: &document.body_tails,
                bound_move_faces: &BTreeSet::new(),
            },
            &head_consumed,
            &mut Vec::new(),
            &mut Vec::new(),
        )
        .unwrap();
        join_targets(&ir)
    };

    let two_nodes = vec![
        DesignCombineBodyNode {
            record_index: 31,
            body_entity_suffix: 7,
            creating_scope_record_index: CREATOR,
        },
        DesignCombineBodyNode {
            record_index: 32,
            body_entity_suffix: 8,
            creating_scope_record_index: CREATOR,
        },
    ];
    assert_eq!(
        run(
            &["f3d:brep:entity#5", "f3d:brep:entity#6"],
            two_nodes.clone()
        ),
        Some(vec![
            EntityRef::Body(BodyId::mint("f3d:brep:entity#5").unwrap()),
            EntityRef::Body(BodyId::mint("f3d:brep:entity#6").unwrap()),
        ])
    );
    assert_eq!(run(&["f3d:brep:entity#5"], two_nodes), None);
    let dup_nodes = vec![
        DesignCombineBodyNode {
            record_index: 31,
            body_entity_suffix: 7,
            creating_scope_record_index: CREATOR,
        },
        DesignCombineBodyNode {
            record_index: 32,
            body_entity_suffix: 7,
            creating_scope_record_index: CREATOR,
        },
    ];
    assert_eq!(
        run(&["f3d:brep:entity#5", "f3d:brep:entity#6"], dup_nodes),
        None
    );
}

/// Operand 20 names no browser node, so the selection keeps its input state,
/// which the document does not store.
#[test]
fn a_target_with_a_browser_node_states_no_body_of_an_unstored_input_state() {
    let creator = with_states(scope_at(DesignFeatureKind::Split, CREATOR), 1, 0);
    let consumer = scope_at(DesignFeatureKind::Extrude, SCOPE);
    let mut records = Document::new([consumer.clone(), creator.clone()])
        .groups([group(0, 100, &[20, 21], DesignOperandRole::BODIES_A)])
        .records;
    records.design_body_bindings = vec![history_only_pair(0, 7, 42, "BREP.a.smbh")];
    records.histories.push(history(&[], &[5, 6]));
    let body_tails = [TailBodyNodes {
        tail_id: format!("{STREAM}:design-body-reference-tail#21"),
        tail_record_index: 21,
        nodes: vec![DesignCombineBodyNode {
            record_index: 31,
            body_entity_suffix: 7,
            creating_scope_record_index: CREATOR,
        }],
    }];
    let targets = cadmpeg_core::serde_erase::json::from_value(cadmpeg_core::json!({
        "at": {"kind": "input"},
        "picks": {"kind": "named", "value": [super::native(20), super::native(21)]}
    }))
    .unwrap();
    let creator_id = crate::record_ids::neutral_feature_id(&creator);
    let features = vec![
        scope_feature(
            &creator,
            FeatureOperation::unresolved(OperationFamily::Extrude),
        ),
        feature(
            "f3d:model:feature#unstated",
            None,
            FeatureOperation::unresolved(OperationFamily::Extrude),
        ),
        scope_feature(&consumer, join(targets)),
    ];
    let held = held_topology(&["f3d:brep:entity#5", "f3d:brep:entity#6"]);
    let (mut ir, scope_def) = base_ir(features, Some((&creator_id, held)));
    let (marks, _) = resolve_removal(
        &mut ir,
        &records,
        &scope_def,
        &body_tails,
        &crate::test_support::history::settled_histories([(
            creator.id.clone(),
            HISTORY.to_owned(),
        )]),
        &BTreeMap::from([(
            ("BREP.a.smbh".to_owned(), 42),
            BodyId::mint("f3d:brep:entity#6").unwrap(),
        )]),
    );
    let FeatureOperation::Extrude(extrude) =
        &ir.design.features.last().unwrap().definition.operation
    else {
        panic!("expected Extrude");
    };
    let Some(Boolean::Apply {
        targets: Some(Targets::Selected(selection)),
        ..
    }) = &extrude.output.boolean
    else {
        panic!("expected selected targets");
    };
    assert_eq!(selection.at, cadmpeg_ir::design::selection::Anchor::Input);
    assert_eq!(picks(selection).len(), 2);
    assert!(picks(selection).iter().all(|pick| pick.resolved.is_none()));
    assert!(marks.iter().all(|mark| !mark.field.ends_with(".resolved")));
    let errors = super::unstored::pick_errors(&ir);
    assert!(errors.is_empty(), "{errors:?}");
}

/// The second node names a body that a scope inserts without a body-map pair,
/// or a scope that the design does not hold.
#[test]
fn the_recipe_of_an_operand_with_several_browser_nodes_names_no_sole_body() {
    const SECOND_CREATOR: u32 = CREATOR + 1;
    const FIRST: &str = "f3d:brep/a.smbh/brep:entity#6";
    const SECOND: &str = "f3d:brep/a.smbh/brep:entity#5";
    let run = |second_scope: Option<u32>, other_component: bool| {
        let creators = [
            with_states(scope_at(DesignFeatureKind::Extrude, CREATOR), 1, 0),
            with_states(scope_at(DesignFeatureKind::Extrude, SECOND_CREATOR), 2, 1),
        ];
        let consumer = with_states(scope_at(DesignFeatureKind::Extrude, SCOPE), 3, 2);
        let scopes = [consumer.clone(), creators[0].clone(), creators[1].clone()];
        let mut document = Document::new(scopes.clone()).groups([group(
            0,
            100,
            &[21],
            DesignOperandRole::BODIES_A,
        )]);
        if let Some(second_scope) = second_scope {
            document.body_tails = vec![TailBodyNodes {
                tail_id: format!("{STREAM}:design-body-reference-tail#21"),
                tail_record_index: 21,
                nodes: [(31, 7, CREATOR), (32, 8, second_scope)]
                    .map(
                        |(record_index, body_entity_suffix, scope)| DesignCombineBodyNode {
                            record_index,
                            body_entity_suffix,
                            creating_scope_record_index: scope,
                        },
                    )
                    .to_vec(),
            }];
        }
        let mut features = creators
            .iter()
            .map(|creator| {
                scope_feature(
                    creator,
                    FeatureOperation::unresolved(OperationFamily::Extrude),
                )
            })
            .collect::<Vec<_>>();
        let last_creator = features[1].id.clone();
        features.push(scope_feature(&consumer, join_of_record_21()));
        let (mut ir, scope_def) = base_ir(
            features,
            Some((&last_creator, held_topology(&[SECOND, FIRST]))),
        );
        let mut records = document.records;
        records
            .histories
            .push(history_of_states(&[&[], &[6], &[5, 6], &[5, 6]]));
        let mut operand = body_recipe(21, 0, (!other_component).then_some(5));
        operand.component_body = other_component.then(|| DesignComponentBody {
            brep_source: "a.smbh".to_owned(),
            slot: 5,
            named_by_node: false,
            named_by_chain: false,
        });
        records.design_body_recipe_operands.push(operand);
        let scope_histories = crate::test_support::history::settled_histories(
            scopes
                .iter()
                .map(|scope| (scope.id.clone(), HISTORY.to_owned())),
        );
        let mut losses = Vec::new();
        resolve_with_head_consumed(
            &mut ir,
            &records,
            &scope_def,
            &Inputs {
                scope_histories: &scope_histories,
                body_tails: &document.body_tails,
                bound_move_faces: &BTreeSet::new(),
            },
            &BTreeMap::new(),
            &mut Vec::new(),
            &mut losses,
        )
        .unwrap();
        let assumed = losses
            .iter()
            .any(|loss| loss.code == F3dLossCode::FeatureBodyTailSlotAssumed.kind());
        (join_targets(&ir), assumed)
    };
    let bodies = |ids: &[&str]| {
        Some(
            ids.iter()
                .map(|id| EntityRef::Body(BodyId::mint(*id).unwrap()))
                .collect::<Vec<_>>(),
        )
    };
    for other_component in [false, true] {
        assert_eq!(
            run(None, other_component),
            (bodies(&[SECOND]), false),
            "no browser node, other component {other_component}"
        );
        assert_eq!(
            run(Some(SECOND_CREATOR), other_component),
            (bodies(&[FIRST, SECOND]), true),
            "two bound nodes, other component {other_component}"
        );
        assert_eq!(
            run(Some(99), other_component),
            (None, false),
            "an unbound node, other component {other_component}"
        );
    }
}

#[test]
fn a_browser_node_confirms_one_of_two_disputed_bodies() {
    let run = |recipe: i64, disputed: i64, node: bool| {
        let creator = with_states(scope_at(DesignFeatureKind::Extrude, CREATOR), 1, 0);
        let consumer = with_states(scope_at(DesignFeatureKind::ReverseNormal, SCOPE), 2, 1);
        let mut document = Document::new([consumer.clone(), creator.clone()]).groups([group(
            0,
            100,
            &[21],
            DesignOperandRole::BODIES_A,
        )]);
        if node {
            document.body_tails = vec![TailBodyNodes {
                tail_id: format!("{STREAM}:design-body-reference-tail#21"),
                tail_record_index: 21,
                nodes: vec![DesignCombineBodyNode {
                    record_index: 21,
                    body_entity_suffix: 7,
                    creating_scope_record_index: CREATOR,
                }],
            }];
        }
        let creator_id = crate::record_ids::neutral_feature_id(&creator);
        let features = vec![
            feature(
                creator_id.as_str(),
                Some(&creator.id),
                FeatureOperation::unresolved(OperationFamily::Extrude),
            ),
            feature(
                crate::record_ids::neutral_feature_id(&consumer).as_str(),
                Some(&consumer.id),
                FeatureOperation::ReverseBodies(Box::new(ReverseBodies::new(
                    crate::design_v11::read::record(21),
                ))),
            ),
        ];
        let (mut ir, scope_def) = base_ir(
            features,
            Some((
                &creator_id,
                held_topology(&["f3d:brep:entity#5", "f3d:brep:entity#6"]),
            )),
        );
        let mut records = document.records;
        records.histories.push(history(&[6], &[5, 6]));
        let mut operand = body_recipe(21, 0, Some(recipe));
        operand.disputed_body_slot = Some(disputed);
        records.design_body_recipe_operands.push(operand);
        let scope_histories = crate::test_support::history::settled_histories([
            (creator.id.clone(), HISTORY.to_owned()),
            (consumer.id.clone(), HISTORY.to_owned()),
        ]);
        let mut losses = Vec::new();
        resolve_with_head_consumed(
            &mut ir,
            &records,
            &scope_def,
            &Inputs {
                scope_histories: &scope_histories,
                body_tails: &document.body_tails,
                bound_move_faces: &BTreeSet::new(),
            },
            &BTreeMap::new(),
            &mut Vec::new(),
            &mut losses,
        )
        .unwrap();
        let FeatureOperation::ReverseBodies(reverse) =
            &ir.design.features.last().unwrap().definition.operation
        else {
            panic!("expected a reversal of bodies");
        };
        let assumed = losses
            .iter()
            .any(|loss| loss.code == F3dLossCode::FeatureBodyDesignLinkAssumed.kind());
        (picks(&reverse.bodies)[0].resolved.clone(), assumed)
    };
    assert_eq!(run(5, 6, true), (Some(body_ref(5)), false));
    assert_eq!(run(6, 5, true), (Some(body_ref(6)), true));
    assert_eq!(run(5, 6, false), (Some(body_ref(5)), true));
}

#[test]
fn standard_combine_falls_back_to_body_reference_tails() {
    let creator = with_states(scope_at(DesignFeatureKind::Split, CREATOR), 1, 0);
    let mut consumer = with_states(scope_at(DesignFeatureKind::Combine, SCOPE), 2, 1);
    let DesignScopePayloadMut::Combine(slot) = consumer.payload_mut() else {
        panic!("expected combine payload");
    };
    slot.operation = Some(DesignCombineOperation {
        form: DesignCombineForm::Standard,
        operation: BooleanKind::Join,
        operation_offset: 10,
        keep_tools: false,
        keep_tools_offset: 14,
        destination: DesignCombineDestination::default(),
        target_record_index: 41,
        target_body_node: None,
        tools: DesignCombineTools {
            first: DesignCombineBodySelection {
                record_index: 42,
                external_identity: None,
                legacy_external_identity: None,
                body_node: None,
            },
            additional: Vec::new(),
        },
        created_body_nodes: Vec::new(),
        consumed_body_nodes: Vec::new(),
    });
    let mut document = Document::new([consumer.clone(), creator.clone()]);
    document.body_tails = vec![
        TailBodyNodes {
            tail_id: format!("{STREAM}:design-body-reference-tail#41"),
            tail_record_index: 41,
            nodes: vec![DesignCombineBodyNode {
                record_index: 51,
                body_entity_suffix: 7,
                creating_scope_record_index: CREATOR,
            }],
        },
        TailBodyNodes {
            tail_id: format!("{STREAM}:design-body-reference-tail#42"),
            tail_record_index: 42,
            nodes: vec![DesignCombineBodyNode {
                record_index: 52,
                body_entity_suffix: 8,
                creating_scope_record_index: CREATOR,
            }],
        },
    ];
    document.records.design_body_bindings = vec![
        history_only_pair(0, 7, 41, "BREP.a.smbh"),
        history_only_pair(1, 8, 42, "BREP.a.smbh"),
    ];
    let operation = FeatureOperation::Combine(Box::new(cadmpeg_ir::design::ops::body::Combine {
        target: Some(crate::design_v11::read::record(41)),
        op: Some(cadmpeg_ir::design::options::BooleanOp::Join),
        tools_after: Some(cadmpeg_ir::design::ops::shared::ToolDisposition::Consumed),
        ..cadmpeg_ir::design::ops::body::Combine::new(crate::design_v11::read::record(42))
    }));
    let creator_id = crate::record_ids::neutral_feature_id(&creator);
    let features = vec![
        feature(
            creator_id.as_str(),
            Some(&creator.id),
            FeatureOperation::unresolved(OperationFamily::Extrude),
        ),
        feature(
            crate::record_ids::neutral_feature_id(&consumer).as_str(),
            Some(&consumer.id),
            operation,
        ),
    ];
    let (mut ir, scope_def) = base_ir(
        features,
        Some((
            &creator_id,
            held_topology(&["f3d:brep:entity#5", "f3d:brep:entity#6"]),
        )),
    );
    let mut records = document.records;
    records.histories.push(history(&[], &[5, 6]));
    let scope_histories = crate::test_support::history::settled_histories([
        (creator.id.clone(), HISTORY.to_owned()),
        (consumer.id.clone(), HISTORY.to_owned()),
    ]);
    let head_consumed = BTreeMap::from([
        (
            ("BREP.a.smbh".to_owned(), 41),
            BodyId::mint("f3d:brep:entity#5").unwrap(),
        ),
        (
            ("BREP.a.smbh".to_owned(), 42),
            BodyId::mint("f3d:brep:entity#6").unwrap(),
        ),
    ]);
    let mut marks = Vec::new();
    let mut losses = Vec::new();
    resolve_with_head_consumed(
        &mut ir,
        &records,
        &scope_def,
        &Inputs {
            scope_histories: &scope_histories,
            body_tails: &document.body_tails,
            bound_move_faces: &BTreeSet::new(),
        },
        &head_consumed,
        &mut marks,
        &mut losses,
    )
    .unwrap();
    let FeatureOperation::Combine(combine) =
        &ir.design.features.last().unwrap().definition.operation
    else {
        panic!("expected Combine");
    };
    assert_eq!(
        picks(combine.target.as_ref().unwrap())[0].resolved,
        Some(body_ref(5))
    );
    assert_eq!(picks(&combine.tools)[0].resolved, Some(body_ref(6)));
    assert!(losses.is_empty(), "{losses:?}");
}

#[test]
fn stateless_remove_body_matches_kept_body_from_creator_state_and_rejects_unknown() {
    let run = |solved: &str, expect: Option<Vec<EntityRef>>| {
        let creator = with_states(scope_at(DesignFeatureKind::Split, CREATOR), 1, 0);
        let consumer = scope_at(DesignFeatureKind::RemoveBody, SCOPE);
        let mut document = tail_document(&consumer, &creator, &[(31, 7)]);
        document.records.design_body_bindings =
            vec![super::tail_bodies::pair(0, 7, Some(solved), false)];
        let operation = document.stated().operation;
        let (mut ir, scope_def) = removal_ir(&creator, &consumer, operation);
        let mut records = document.records;
        records.histories.push(history(&[5], &[5, 6]));
        records.body_slots = crate::design_v11::records::BodySlotIndex::build(
            &records.histories,
            &records.design_parameter_scopes,
            &records.design_construction_operand_groups,
            Some(&document.body_tails),
        );
        let scope_histories = crate::test_support::history::settled_histories([(
            creator.id.clone(),
            HISTORY.to_owned(),
        )]);
        let (marks, losses) = resolve_removal(
            &mut ir,
            &records,
            &scope_def,
            &document.body_tails,
            &scope_histories,
            &BTreeMap::new(),
        );
        let bodies = delete_bodies(ir.design.features.last().unwrap());
        match expect {
            Some(expected) => assert_bound(bodies, expected, &marks, &losses),
            None => assert_unbound(bodies, &losses),
        }
    };
    run("f3d:brep:entity#5", Some(body_ref(5)));
    run("f3d:brep:entity#9", None);
}

#[test]
fn fallback_history_only_pair_resolves_unique_blob_via_head_consumed() {
    let run = |with_head: bool| {
        let creator = with_states(scope_at(DesignFeatureKind::Split, CREATOR), 1, 0);
        let consumer = scope_at(DesignFeatureKind::RemoveBody, SCOPE);
        let mut document = tail_document(&consumer, &creator, &[(31, 7)]);
        document.records.design_body_bindings = vec![history_only_pair(0, 7, 42, "BREP.a.smbh")];
        let operation = document.stated().operation;
        let (mut ir, scope_def) = removal_ir(&creator, &consumer, operation);
        let mut records = document.records;
        records.histories.push(history(&[], &[5, 6]));
        let mut other = history(&[], &[7]);
        other.id = "f3d:asset/Breps.BlobParts/BREP.b.smbh:asm-history#1".to_owned();
        records.histories.push(other);
        let head_consumed = if with_head {
            BTreeMap::from([(
                ("BREP.a.smbh".to_owned(), 42),
                BodyId::mint("f3d:brep:entity#6").unwrap(),
            )])
        } else {
            BTreeMap::new()
        };
        let (marks, losses) = resolve_removal(
            &mut ir,
            &records,
            &scope_def,
            &document.body_tails,
            &ScopeHistories::default(),
            &head_consumed,
        );
        let bodies = delete_bodies(ir.design.features.last().unwrap());
        if with_head {
            assert_bound(bodies, body_ref(6), &marks, &losses);
        } else {
            assert_unbound(bodies, &losses);
        }
    };
    run(true);
    run(false);
}
