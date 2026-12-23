// SPDX-License-Identifier: Apache-2.0
//! Unit tests for `head_consumed` body-tail matching, multi-node operand
//! tails, and `Standard` `Combine` tail fallback.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use cadmpeg_ir::design::feature::{FeatureOperation, OperationFamily};
use cadmpeg_ir::design::options::{Boolean, NativeOption, NativeOptions, SolidOutput, Targets};
use cadmpeg_ir::design::refs::EntityRef;
use cadmpeg_ir::document::Topology;
use cadmpeg_ir::ids::BodyId;
use cadmpeg_ir::Exactness;

use super::tail_bodies::{history, with_states, CREATOR, HISTORY};
use super::{base_ir, body_recipe, feature, resolve_with_head_consumed, Inputs};
use crate::design::decode::body_reference_tails::TailBodyNodes;
use crate::design_v11::body::tests::{group, picks, scope_at, Document, SCOPE, STREAM};
use crate::loss::F3dLossCode;
use crate::records::bodies::{DesignBodyBinding, DesignBodyBindingWire};
use crate::records::feature::combine::{
    BooleanKind, DesignCombineBodyNode, DesignCombineBodySelection, DesignCombineDestination,
    DesignCombineForm, DesignCombineOperation, DesignCombineTools,
};
use crate::records::feature::scope::{DesignFeatureKind, DesignScopePayloadMut};
use crate::records::topology::extrude_selection::DesignOperandRole;

fn history_only_pair(
    ordinal: u64,
    suffix: u64,
    asm_body_key: u64,
    blob_name: &str,
) -> DesignBodyBinding {
    DesignBodyBinding::try_from(DesignBodyBindingWire {
        component_owner: None,
        component_owner_unresolved: false,
        history_only: true,
        selector_ordinal: false,
        consumers: Vec::new(),
        id: format!("{STREAM}:design-body-binding#{}", 20 + ordinal * 100),
        stream: "Design/BulkStream.dat".into(),
        pair_count: 4,
        pair_ordinal: u32::try_from(ordinal).unwrap(),
        asm_body_key,
        asm_body_key_offset: 20 + ordinal * 100,
        entity_suffix: suffix,
        entity_suffix_offset: 28 + ordinal * 100,
        blob_name: blob_name.into(),
        blob_name_offset: 40 + ordinal * 100,
        body: None,
    })
    .unwrap()
}

fn held_topology(ids: &[&str]) -> Topology {
    let mut held = Topology::default();
    for id in ids {
        let mut body = cadmpeg_ir::examples::unit_cube()
            .unwrap()
            .geometry
            .bodies
            .remove(0);
        body.id = BodyId::mint(*id).unwrap();
        held.bodies.push(body);
    }
    held
}

fn body_ref(slot: i64) -> Vec<EntityRef> {
    vec![EntityRef::Body(
        BodyId::mint(format!("f3d:brep:entity#{slot}")).unwrap(),
    )]
}

/// With `two_histories`, a second history stores states of the same
/// identities, no scope is bound to a history, and the blob name of the
/// history-only pair selects the history.
fn history_only_multi_body_insertion(two_histories: bool) {
    let creator = with_states(scope_at(DesignFeatureKind::Split, CREATOR), 1, 0);
    let consumer = with_states(scope_at(DesignFeatureKind::RemoveBody, SCOPE), 2, 1);
    let mut document = Document::new([consumer.clone(), creator.clone()]).groups([group(
        0,
        100,
        &[21],
        DesignOperandRole::BODIES_A,
    )]);
    document.body_tails = vec![TailBodyNodes {
        tail_id: format!("{STREAM}:design-body-reference-tail#21"),
        tail_record_index: 21,
        nodes: vec![DesignCombineBodyNode {
            record_index: 31,
            body_entity_suffix: 7,
            creating_scope_record_index: CREATOR,
        }],
    }];
    document.records.design_body_bindings = vec![history_only_pair(0, 7, 42, "BREP.a.smbh")];
    let operation = document.stated().operation;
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
    let scope_histories = if two_histories {
        let mut other = history(&[], &[7]);
        other.id = "f3d:asset/Breps.BlobParts/BREP.b.smbh:asm-history#1".to_owned();
        records.histories.push(other);
        HashMap::new()
    } else {
        HashMap::from([
            (creator.id.clone(), HISTORY.to_owned()),
            (consumer.id.clone(), HISTORY.to_owned()),
        ])
    };
    let head_consumed = BTreeMap::from([(
        ("BREP.a.smbh".to_owned(), 42),
        BodyId::mint("f3d:brep:entity#6").unwrap(),
    )]);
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
    let FeatureOperation::DeleteBodies(delete) =
        &ir.design.features.last().unwrap().definition.operation
    else {
        panic!("expected DeleteBodies");
    };
    assert_eq!(picks(&delete.bodies)[0].resolved, Some(body_ref(6)));
    assert!(losses.is_empty(), "{losses:?}");
    assert!(marks
        .iter()
        .any(|mark| mark.field.ends_with(".resolved") && mark.exactness == Exactness::Derived));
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
        let mut document = Document::new([consumer.clone(), creator.clone()]).groups([group(
            0,
            100,
            &[21],
            DesignOperandRole::BODIES_A,
        )]);
        document.body_tails = vec![TailBodyNodes {
            tail_id: format!("{STREAM}:design-body-reference-tail#21"),
            tail_record_index: 21,
            nodes: vec![DesignCombineBodyNode {
                record_index: 31,
                body_entity_suffix: 7,
                creating_scope_record_index: CREATOR,
            }],
        }];
        document.records.design_body_bindings = vec![history_only_pair(0, 7, 42, "BREP.a.smbh")];
        let operation = document.stated().operation;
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
        records.histories.push(history(&[], inserted));
        let scope_histories = HashMap::from([
            (creator.id.clone(), HISTORY.to_owned()),
            (consumer.id.clone(), HISTORY.to_owned()),
        ]);
        let head_consumed =
            BTreeMap::from([((head_blob.to_owned(), 42), BodyId::mint(head_body).unwrap())]);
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
            &mut Vec::new(),
            &mut losses,
        )
        .unwrap();
        let FeatureOperation::DeleteBodies(delete) =
            &ir.design.features.last().unwrap().definition.operation
        else {
            panic!("expected DeleteBodies");
        };
        assert_eq!(picks(&delete.bodies)[0].resolved, None);
        assert!(losses
            .iter()
            .any(|loss| loss.code == F3dLossCode::FeatureBodyTailUnbound.kind()));
    }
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
        let operation =
            FeatureOperation::Extrude(Box::new(cadmpeg_ir::design::ops::swept::Extrude {
                profile: crate::design_v11::selections::unread(),
                loops: None,
                direction: None,
                origin: None,
                span: None,
                draft: None,
                fit: None,
                outside: None,
                sheet_cut: None,
                output: SolidOutput {
                    body: None,
                    boolean: Some(Boolean::Apply {
                        op: cadmpeg_ir::design::options::BooleanOp::Join,
                        targets: Some(Targets::Selected(crate::design_v11::read::record(21))),
                    }),
                },
                native_options: cadmpeg_ir::design::options::NativeOptions::new(),
                source_settings: cadmpeg_ir::design::options::NativeOptions::new(),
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
        let (mut ir, scope_def) = base_ir(features, Some((&creator_id, held_topology(held_ids))));
        let mut records = document.records;
        records.histories.push(history(&[], &[5, 6]));
        let scope_histories = HashMap::from([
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
    // Missing one of the two bodies leaves the pick completely unbound.
    assert_eq!(run(&["f3d:brep:entity#5"], two_nodes), None);
    // Two nodes referencing the same slot stay unbound.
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

#[test]
fn a_browser_node_confirms_one_of_two_disputed_bodies() {
    // The creating state inserts body 5 beside body 6, so the node names body 5.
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
                FeatureOperation::Native {
                    kind: cadmpeg_ir::codec_name!("f3d:reverse_shape"),
                    marker: None,
                    native_options: NativeOptions::from([(
                        cadmpeg_ir::codec_name!("f3d:bodies"),
                        NativeOption::Selection(crate::design_v11::read::record(21)),
                    )]),
                    source_settings: NativeOptions::new(),
                },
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
        let scope_histories = HashMap::from([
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
        let FeatureOperation::Native { native_options, .. } =
            &ir.design.features.last().unwrap().definition.operation
        else {
            panic!("expected a native operation");
        };
        let NativeOption::Selection(bodies) =
            &native_options[&cadmpeg_ir::codec_name!("f3d:bodies")]
        else {
            panic!("expected a body selection");
        };
        let assumed = losses
            .iter()
            .any(|loss| loss.code == F3dLossCode::FeatureBodyDesignLinkAssumed.kind());
        (picks(bodies)[0].resolved.clone(), assumed)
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
        tools: crate::design_v11::read::record(42),
        op: Some(cadmpeg_ir::design::options::BooleanOp::Join),
        tools_after: Some(cadmpeg_ir::design::ops::shared::ToolDisposition::Consumed),
        new_component: None,
        native_options: cadmpeg_ir::design::options::NativeOptions::new(),
        source_settings: cadmpeg_ir::design::options::NativeOptions::new(),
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
    let scope_histories = HashMap::from([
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
    let run =
        |solved: &str, expect: Option<Vec<EntityRef>>| {
            let creator = with_states(scope_at(DesignFeatureKind::Split, CREATOR), 1, 0);
            let consumer = scope_at(DesignFeatureKind::RemoveBody, SCOPE);
            let mut document = Document::new([consumer.clone(), creator.clone()]).groups([group(
                0,
                100,
                &[21],
                DesignOperandRole::BODIES_A,
            )]);
            document.body_tails = vec![TailBodyNodes {
                tail_id: format!("{STREAM}:design-body-reference-tail#21"),
                tail_record_index: 21,
                nodes: vec![DesignCombineBodyNode {
                    record_index: 31,
                    body_entity_suffix: 7,
                    creating_scope_record_index: CREATOR,
                }],
            }];
            document.records.design_body_bindings =
                vec![super::tail_bodies::pair(0, 7, Some(solved), false)];
            let operation = document.stated().operation;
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
            records.histories.push(history(&[5], &[5, 6]));
            records.body_slots = crate::design_v11::records::BodySlotIndex::build(
                &records.histories,
                &records.design_parameter_scopes,
                &records.design_construction_operand_groups,
                Some(&document.body_tails),
            );
            let scope_histories = HashMap::from([(creator.id.clone(), HISTORY.to_owned())]);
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
                &BTreeMap::new(),
                &mut marks,
                &mut losses,
            )
            .unwrap();
            let FeatureOperation::DeleteBodies(delete) =
                &ir.design.features.last().unwrap().definition.operation
            else {
                panic!("expected DeleteBodies");
            };
            assert_eq!(picks(&delete.bodies)[0].resolved, expect);
            if expect.is_some() {
                assert!(losses.is_empty(), "{losses:?}");
                assert!(marks.iter().any(|mark| mark.field.ends_with(".resolved")
                    && mark.exactness == Exactness::Derived));
            } else {
                assert!(losses
                    .iter()
                    .any(|loss| loss.code == F3dLossCode::FeatureBodyTailUnbound.kind()));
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
        let mut document = Document::new([consumer.clone(), creator.clone()]).groups([group(
            0,
            100,
            &[21],
            DesignOperandRole::BODIES_A,
        )]);
        document.body_tails = vec![TailBodyNodes {
            tail_id: format!("{STREAM}:design-body-reference-tail#21"),
            tail_record_index: 21,
            nodes: vec![DesignCombineBodyNode {
                record_index: 31,
                body_entity_suffix: 7,
                creating_scope_record_index: CREATOR,
            }],
        }];
        document.records.design_body_bindings = vec![history_only_pair(0, 7, 42, "BREP.a.smbh")];
        let operation = document.stated().operation;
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
        let mut marks = Vec::new();
        let mut losses = Vec::new();
        resolve_with_head_consumed(
            &mut ir,
            &records,
            &scope_def,
            &Inputs {
                scope_histories: &HashMap::new(),
                body_tails: &document.body_tails,
                bound_move_faces: &BTreeSet::new(),
            },
            &head_consumed,
            &mut marks,
            &mut losses,
        )
        .unwrap();
        let FeatureOperation::DeleteBodies(delete) =
            &ir.design.features.last().unwrap().definition.operation
        else {
            panic!("expected DeleteBodies");
        };
        if with_head {
            assert_eq!(picks(&delete.bodies)[0].resolved, Some(body_ref(6)));
            assert!(losses.is_empty(), "{losses:?}");
            assert!(marks
                .iter()
                .any(|mark| mark.field.ends_with(".resolved")
                    && mark.exactness == Exactness::Derived));
        } else {
            assert_eq!(picks(&delete.bodies)[0].resolved, None);
            assert!(losses
                .iter()
                .any(|loss| loss.code == F3dLossCode::FeatureBodyTailUnbound.kind()));
        }
    };
    run(true);
    run(false);
}
