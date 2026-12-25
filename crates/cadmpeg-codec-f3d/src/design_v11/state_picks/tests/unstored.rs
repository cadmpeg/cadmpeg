// SPDX-License-Identifier: Apache-2.0
//! Blend picks whose entering state a later item's evaluation stores, or that
//! the document does not store.

use cadmpeg_ir::design::selection::Members;

use super::*;

/// The rules of the errors that the validator finds in the picks of `ir`.
pub(super) fn pick_errors(ir: &CadIr) -> Vec<String> {
    let mut ir = ir.clone();
    for feature in &mut ir.design.features {
        feature.native_ref = None;
    }
    validate_neutral(&ir)
        .unwrap()
        .findings
        .into_iter()
        .filter(|finding| finding.severity == Severity::Error)
        .map(|finding| finding.rule.to_string())
        .filter(|rule| {
            rule == "design.resolved-without-stored-state"
                || rule == "design.pick-resolved-entity-not-record-anchored"
        })
        .collect()
}

fn id(name: &str) -> FeatureId {
    FeatureId::mint(format!("f3d:model:feature#{name}")).unwrap()
}

/// A Fillet whose edge rule takes the edges of face operand 201, and whose
/// resolved edges `edges` state, if any.
fn fillet(scope: &str, edges: Option<[&str; 2]>) -> Feature {
    let together = |index: usize, x: f64| {
        let mut pick = cadmpeg_core::json!({
            "target": {"kind": "native", "value": {}},
            "witness": {"point": {"x": x, "y": 0.0, "z": 0.0}, "curves": []}
        });
        if let Some(edges) = edges {
            pick["resolved"] = cadmpeg_core::json!([{"kind": "edge", "value": edges[index]}]);
        }
        pick
    };
    feature(
        id("fillet").as_str(),
        Some(scope),
        json::from_value(cadmpeg_core::json!({
            "kind": "fillet",
            "value": {
                "sets": [{
                    "kind": "edges",
                    "edges": {
                        "at": {"kind": "input"},
                        "picks": {
                            "kind": "rule",
                            "value": {
                                "terms": [{
                                    "rule": {"kind": "of", "value": {"kind": "edge"}},
                                    "seeds": [{
                                        "target": {"kind": "native", "value": {}},
                                        "native": {"codec": "f3d", "value": {"kind": "integers", "value": [201]}}
                                    }]
                                }],
                                "excluded": [],
                                "resolved": [together(0, 0.0), together(1, 1.0)]
                            }
                        }
                    },
                    "section": {},
                    "hold": [null, null]
                }],
                "controls": {"corners": [], "limits": [], "transitions": []},
                "native_options": {},
                "source_settings": {}
            }
        }))
        .unwrap(),
    )
}

fn extrude(name: &str) -> Feature {
    feature(
        id(name).as_str(),
        None,
        FeatureOperation::unresolved(OperationFamily::Extrude),
    )
}

/// The records of the Fillet's input body: face 10 and its edges 20 and 21.
fn input_records() -> Topology {
    let mut topology = Topology::default();
    topology.faces.push(bare_face("f3d:brep:entity#10"));
    topology.edges.push(bare_edge("f3d:brep:entity#20"));
    topology.edges.push(bare_edge("f3d:brep:entity#21"));
    topology
}

fn evaluation(
    scope: &ProductDefinitionId,
    after: &str,
    base: StateBase,
    records: Topology,
) -> Evaluation {
    Evaluation {
        id: EvaluationId::mint(format!("f3d:eval:evaluation#after-{after}")).unwrap(),
        scope: scope.clone(),
        of: Evaluated::State(Position::After(Member::Feature(id(after)))),
        configuration: None,
        status: EvaluationStatus::Current,
        content: Some(StateContent {
            base,
            delta: StateDelta {
                records,
                ..StateDelta::default()
            },
        }),
        native_ref: None,
    }
}

fn of_evaluation(after: &str) -> StateBase {
    StateBase::Evaluation(EvaluationId::mint(format!("f3d:eval:evaluation#after-{after}")).unwrap())
}

fn records() -> Records {
    let mut records = Records::default();
    records
        .design_parameter_scopes
        .push(scope_at(DesignFeatureKind::Fillet, SCOPE));
    records
        .design_face_operands
        .push(face_operand(201, 0, vec![10]));
    let mut operands = group(0, 200, &[201], DesignOperandRole::ROLE_0X9);
    operands.selected = Some(DesignGroupSelection {
        entity: DesignGroupEntity::Edge,
        state_id: 1,
        slots: vec![20, 21],
        member_slots: vec![None],
        inferred: true,
        member_evidence: Vec::new(),
    });
    records.design_construction_operand_groups.push(operands);
    records
}

fn run(ir: &mut CadIr, scope: &ProductDefinitionId, marks: &mut Vec<Mark>) -> Vec<String> {
    let mut losses = Vec::new();
    resolve(
        ir,
        &records(),
        scope,
        &Inputs {
            scope_histories: &HashMap::new(),
            body_tails: &[],
            bound_move_faces: &BTreeSet::new(),
        },
        marks,
        &mut losses,
    )
    .unwrap();
    losses
        .into_iter()
        .filter(|loss| loss.code == F3dLossCode::FeaturePickStateUnstored.kind())
        .map(|loss| loss.message)
        .collect()
}

fn resolved_edges(ir: &CadIr) -> Vec<Option<Vec<EntityRef>>> {
    let fillet = ir
        .design
        .features
        .iter()
        .find(|feature| feature.id == id("fillet"))
        .unwrap();
    let FeatureOperation::Fillet(fillet) = &fillet.definition.operation else {
        panic!("expected fillet");
    };
    let FilletSet::Edges { edges, .. } = &fillet.sets[0] else {
        panic!("expected edge fillet");
    };
    let Picks::Rule { resolved, .. } = &edges.picks else {
        panic!("expected rule picks");
    };
    resolved
        .iter()
        .flat_map(Members::as_slice)
        .map(|pick| pick.resolved.clone())
        .collect()
}

fn edge(id: &str) -> Vec<EntityRef> {
    vec![EntityRef::Edge(EdgeId::mint(id).unwrap())]
}

/// The timeline is Extrude 1, Fillet, Extrude 2. The evaluations run from the
/// state after the Fillet through the state after Extrude 2 to the state
/// after Extrude 1, so Extrude 2 lies before the Fillet in evaluation order
/// and after it in timeline order. Only the delta of the state after Extrude
/// 2 stores the records of the Fillet's edges; the Fillet's entering state,
/// the state after Extrude 1, holds them through its base.
#[test]
fn a_blend_resolves_its_edges_in_an_entering_state_whose_records_a_later_item_stores() {
    let scope_id = scope_at(DesignFeatureKind::Fillet, SCOPE).id;
    let (mut ir, scope) = base_ir(
        vec![
            extrude("extrude-1"),
            fillet(&scope_id, None),
            extrude("extrude-2"),
        ],
        None,
    );
    ir.design.evaluations = vec![
        evaluation(&scope, "fillet", StateBase::Empty, Topology::default()),
        evaluation(
            &scope,
            "extrude-2",
            of_evaluation("fillet"),
            input_records(),
        ),
        evaluation(
            &scope,
            "extrude-1",
            of_evaluation("extrude-2"),
            Topology::default(),
        ),
    ];
    let losses = run(&mut ir, &scope, &mut Vec::new());
    assert_eq!(
        resolved_edges(&ir),
        [
            Some(edge("f3d:brep:entity#20")),
            Some(edge("f3d:brep:entity#21"))
        ]
    );
    assert!(losses.is_empty(), "{losses:?}");
    assert!(pick_errors(&ir).is_empty(), "{:?}", pick_errors(&ir));
}

/// The timeline is Extrude 1, Extrude 2, Fillet, then `later` Extrudes. Only
/// the state after Extrude 1 is stored, so the Fillet's entering state, the
/// state after Extrude 2, is not. The resolved edges that the Fillet's records
/// state have no state to resolve in, and the document keeps no mark for them.
#[track_caller]
fn assert_a_blend_without_a_stored_entering_state_gives_up_its_edges(later: usize) {
    let scope_id = scope_at(DesignFeatureKind::Fillet, SCOPE).id;
    let mut timeline = vec![
        extrude("extrude-1"),
        extrude("extrude-2"),
        fillet(
            &scope_id,
            Some(["f3d:brep:entity#20", "f3d:brep:entity#21"]),
        ),
    ];
    timeline.extend((0..later).map(|at| {
        feature(
            id(&format!("later-{at}")).as_str(),
            Some(&scope_id),
            FeatureOperation::unresolved(OperationFamily::Extrude),
        )
    }));
    let (mut ir, scope) = base_ir(timeline, None);
    ir.design.evaluations = vec![evaluation(
        &scope,
        "extrude-1",
        StateBase::Empty,
        input_records(),
    )];
    let fixture = pick_errors(&ir);
    assert!(
        !fixture.is_empty()
            && fixture
                .iter()
                .all(|rule| rule == "design.resolved-without-stored-state"),
        "{fixture:?}"
    );
    let mut marks = vec![Mark {
        owner: MarkOwner::Feature(id("fillet")),
        field: "value.sets.0.edges.picks.value.resolved.0.resolved".to_owned(),
        exactness: Exactness::Inferred,
    }];
    let losses = run(&mut ir, &scope, &mut marks);
    assert_eq!(resolved_edges(&ir), [None, None]);
    assert_eq!(losses.len(), 1, "{losses:?}");
    assert!(losses[0].contains("2 picks"), "{losses:?}");
    assert!(marks.is_empty(), "{marks:?}");
    assert!(pick_errors(&ir).is_empty(), "{:?}", pick_errors(&ir));
}

#[test]
fn a_blend_whose_entering_state_is_not_stored_states_no_resolved_edges() {
    assert_a_blend_without_a_stored_entering_state_gives_up_its_edges(0);
}

#[test]
fn a_blend_gives_up_the_marks_of_its_document_where_threads_share_the_walk() {
    assert_a_blend_without_a_stored_entering_state_gives_up_its_edges(
        super::super::SHARED_WALK_FEATURES,
    );
}
