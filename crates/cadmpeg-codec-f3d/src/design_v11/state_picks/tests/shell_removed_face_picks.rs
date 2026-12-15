// SPDX-License-Identifier: Apache-2.0

use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::ops::dressup::{BlendControls, Chamfer, ChamferSet, ShellFeature};
use cadmpeg_ir::design::options::{Thickness, WallSide};
use cadmpeg_ir::design::selection::{Anchor, PickTarget};
use cadmpeg_ir::scalar::PositiveLength;
use cadmpeg_ir::topology::Body;

use super::*;

fn bare_body(id: &str) -> Body {
    let mut body = cadmpeg_ir::examples::unit_cube()
        .unwrap()
        .geometry
        .bodies
        .remove(0);
    body.id = BodyId::mint(id).unwrap();
    body
}

fn named_picks(records: &[u32]) -> cadmpeg_ir::design::selection::SetSelection {
    let picks: Vec<_> = records
        .iter()
        .map(|&record| {
            cadmpeg_core::json!({
                "target": {"kind": "native", "value": {}},
                "native": {"codec": "f3d", "value": {"kind": "integers", "value": [i64::from(record)]}}
            })
        })
        .collect();
    json::from_value(cadmpeg_core::json!({
        "at": Anchor::Input,
        "picks": {"kind": "named", "value": picks}
    }))
    .unwrap()
}

fn chamfer(edge_record: u32) -> FeatureOperation {
    FeatureOperation::Chamfer(Box::new(Chamfer {
        sets: vec![ChamferSet {
            edges: json::from_value(cadmpeg_core::json!({
                "at": Anchor::Input,
                "picks": {"kind": "named", "value": [{
                    "target": {"kind": "native", "value": {}},
                    "native": {"codec": "f3d", "value": {"kind": "integers", "value": [i64::from(edge_record)]}}
                }]}
            }))
            .unwrap(),
            size: None,
            reference: None,
            flip: None,
            measure: None,
        }],
        controls: BlendControls {
            corner_style: None,
            corners: Vec::new(),
            limits: Vec::new(),
            keep: None,
            transitions: Vec::new(),
            overflow: None,
            keep_features: None,
            round_corners: None,
        },
        native_options: BTreeMap::default(),
        source_settings: BTreeMap::default(),
    }))
}

fn shell_op(bodies: Option<&[u32]>, removed: &[u32], mm: f64, side: WallSide) -> FeatureOperation {
    FeatureOperation::Shell(Box::new(ShellFeature {
        bodies: bodies.map(named_picks),
        removed: named_picks(removed),
        thickness: Some(Thickness::OneSide {
            value: PositiveLength::new(mm).map(Dimension::Literal),
            side: Some(side),
        }),
        faces: Vec::new(),
        join: None,
        face_meeting: None,
        native_options: BTreeMap::default(),
        source_settings: BTreeMap::default(),
    }))
}

#[test]
fn box_extrude_shell_removing_top_face_and_two_edge_chamfers_resolve_against_input_states() {
    let box_id = FeatureId::mint("f3d:model:feature#box-extrude").unwrap();
    let shell_id = FeatureId::mint("f3d:model:feature#shell-1").unwrap();
    let chamfer_1_id = FeatureId::mint("f3d:model:feature#chamfer-1").unwrap();
    let chamfer_2_id = FeatureId::mint("f3d:model:feature#chamfer-2").unwrap();

    let extrude = feature(
        box_id.as_str(),
        None,
        FeatureOperation::unresolved(OperationFamily::Extrude),
    );
    let shell = feature(
        shell_id.as_str(),
        Some(&format!("{STREAM}:design-parameter-scope#{SCOPE}")),
        shell_op(Some(&[101]), &[201], 2.0, WallSide::Inside),
    );
    let chamfer_1 = feature(
        chamfer_1_id.as_str(),
        Some(&format!("{STREAM}:design-parameter-scope#20")),
        chamfer(301),
    );
    let chamfer_2 = feature(
        chamfer_2_id.as_str(),
        Some(&format!("{STREAM}:design-parameter-scope#30")),
        chamfer(401),
    );

    let box_topology = Topology {
        bodies: vec![bare_body("f3d:brep:entity#1")],
        faces: vec![
            bare_face("f3d:brep:entity#1"),
            bare_face("f3d:brep:entity#2"),
        ],
        ..Topology::default()
    };
    let (mut ir, definition) = base_ir(
        vec![extrude, shell, chamfer_1, chamfer_2],
        Some((&box_id, box_topology)),
    );
    let shell_topology = Topology {
        bodies: vec![bare_body("f3d:brep:entity#1")],
        faces: vec![bare_face("f3d:brep:entity#1")],
        edges: vec![
            bare_edge("f3d:brep:entity#21"),
            bare_edge("f3d:brep:entity#22"),
        ],
        ..Topology::default()
    };
    let chamfer_1_topology = Topology {
        bodies: vec![bare_body("f3d:brep:entity#1")],
        faces: vec![bare_face("f3d:brep:entity#1")],
        edges: vec![bare_edge("f3d:brep:entity#22")],
        ..Topology::default()
    };
    for (idx, (feat, records)) in [
        (&shell_id, shell_topology),
        (&chamfer_1_id, chamfer_1_topology),
    ]
    .into_iter()
    .enumerate()
    {
        ir.design.evaluations.push(Evaluation {
            id: EvaluationId::mint(format!("f3d:eval:evaluation#shell-{idx}")).unwrap(),
            scope: definition.clone(),
            of: Evaluated::State(Position::After(Member::Feature(feat.clone()))),
            configuration: None,
            status: EvaluationStatus::Current,
            content: Some(StateContent {
                base: StateBase::Empty,
                delta: StateDelta {
                    records,
                    ..StateDelta::default()
                },
            }),
            native_ref: None,
        });
    }

    let mut records = Records::default();
    records
        .design_parameter_scopes
        .push(crate::design_v11::body::tests::scope(
            DesignFeatureKind::Shell,
        ));
    records
        .design_parameter_scopes
        .push(scope_at(DesignFeatureKind::Chamfer, 20));
    records
        .design_parameter_scopes
        .push(scope_at(DesignFeatureKind::Chamfer, 30));
    records
        .design_body_recipe_operands
        .push(body_recipe(101, 0, Some(1)));
    let mut removed_group = group(1, 200, &[201], DesignOperandRole::ROLE_0X10);
    removed_group.selected = Some(DesignGroupSelection {
        entity: DesignGroupEntity::Face,
        state_id: 1,
        slots: vec![2],
        member_slots: vec![Some(2)],
        inferred: false,
        member_evidence: Vec::new(),
    });
    records
        .design_construction_operand_groups
        .push(removed_group);

    let mut edge_op = |scope_rec: u32, rec: u32, slot: i64| {
        let mut grp = group(0, rec - 1, &[rec], DesignOperandRole::BODIES_B);
        grp.scope_record_index = scope_rec;
        grp.selected = Some(DesignGroupSelection {
            entity: DesignGroupEntity::Edge,
            state_id: i64::from(scope_rec),
            slots: vec![slot],
            member_slots: vec![Some(slot)],
            inferred: false,
            member_evidence: Vec::new(),
        });
        records.design_construction_operand_groups.push(grp);
    };
    edge_op(20, 301, 21);
    edge_op(30, 401, 22);

    let mut marks = Vec::new();
    let mut losses = Vec::new();
    resolve(
        &mut ir,
        &records,
        &definition,
        &Inputs {
            scope_histories: &HashMap::new(),
            body_tails: &[],
            bound_move_faces: &BTreeSet::new(),
        },
        &mut marks,
        &mut losses,
    )
    .unwrap();

    let FeatureOperation::Shell(shell) = &ir.design.features[1].definition.operation else {
        panic!("expected a Shell operation")
    };
    assert_eq!(
        shell.thickness,
        Some(Thickness::OneSide {
            value: PositiveLength::new(2.0).map(Dimension::Literal),
            side: Some(WallSide::Inside),
        })
    );
    let Picks::Named(body_picks) = &shell.bodies.as_ref().unwrap().picks else {
        panic!("expected named body picks")
    };
    assert_eq!(
        body_picks.as_slice()[0].resolved,
        Some(vec![EntityRef::Body(
            BodyId::mint("f3d:brep:entity#1").unwrap()
        )])
    );
    let Picks::Named(removed_picks) = &shell.removed.picks else {
        panic!("expected named removed face picks")
    };
    assert_eq!(
        removed_picks.as_slice()[0].resolved,
        Some(vec![EntityRef::Face(
            FaceId::mint("f3d:brep:entity#2").unwrap()
        )])
    );
    assert!(
        !losses.iter().any(|loss| {
            loss.code == F3dLossCode::FeatureShellRemovedFaceUnresolved.kind()
                || loss.code == F3dLossCode::FeatureDesignOperandNative.kind()
        }),
        "unexpected losses: {losses:#?}"
    );

    for (index, expected_edge) in [(2, "f3d:brep:entity#21"), (3, "f3d:brep:entity#22")] {
        let FeatureOperation::Chamfer(chamfer) = &ir.design.features[index].definition.operation
        else {
            panic!("expected Chamfer at index {index}")
        };
        let Picks::Named(edge_picks) = &chamfer.sets[0].edges.picks else {
            panic!("expected named chamfer edges")
        };
        assert_eq!(
            edge_picks.as_slice()[0].resolved,
            Some(vec![EntityRef::Edge(EdgeId::mint(expected_edge).unwrap())])
        );
    }
}

#[test]
fn shell_outside_thickness_and_unresolved_removed_faces_report_explicit_losses() {
    for with_input_state in [true, false] {
        let box_id = FeatureId::mint("f3d:model:feature#box-extrude").unwrap();
        let shell_id = FeatureId::mint("f3d:model:feature#shell-1").unwrap();
        let extrude = feature(
            box_id.as_str(),
            None,
            FeatureOperation::unresolved(OperationFamily::Extrude),
        );
        let shell = feature(
            shell_id.as_str(),
            Some(&format!("{STREAM}:design-parameter-scope#{SCOPE}")),
            shell_op(None, &[201, 202], 1.5, WallSide::Outside),
        );
        let anchor = if with_input_state { &box_id } else { &shell_id };
        let (mut ir, definition) = base_ir(
            vec![extrude, shell],
            Some((
                anchor,
                Topology {
                    faces: vec![bare_face("f3d:brep:entity#2")],
                    ..Topology::default()
                },
            )),
        );
        let mut records = Records::default();
        records
            .design_parameter_scopes
            .push(crate::design_v11::body::tests::scope(
                DesignFeatureKind::Shell,
            ));
        let mut multi_boundary = face_operand(201, 0, Vec::new());
        multi_boundary.recipe_face_bindings = Some(vec![8, 9]);
        records
            .design_face_operands
            .extend([multi_boundary, face_operand(202, 1, vec![99])]);

        let mut losses = Vec::new();
        resolve(
            &mut ir,
            &records,
            &definition,
            &Inputs {
                scope_histories: &HashMap::new(),
                body_tails: &[],
                bound_move_faces: &BTreeSet::new(),
            },
            &mut Vec::new(),
            &mut losses,
        )
        .unwrap();

        let FeatureOperation::Shell(shell) = &ir.design.features[1].definition.operation else {
            panic!("expected a Shell")
        };
        assert_eq!(
            shell.thickness,
            Some(Thickness::OneSide {
                value: PositiveLength::new(1.5).map(Dimension::Literal),
                side: Some(WallSide::Outside),
            })
        );
        let Picks::Named(picks) = &shell.removed.picks else {
            panic!("expected named picks")
        };
        assert!(picks
            .as_slice()
            .iter()
            .all(|pick| pick.resolved.is_none()
                && pick.target == (PickTarget::Native { within: None })));

        let unresolved: Vec<_> = losses
            .iter()
            .filter(|loss| loss.code == F3dLossCode::FeatureShellRemovedFaceUnresolved.kind())
            .map(|loss| loss.message.as_str())
            .collect();
        if with_input_state {
            assert_eq!(
                unresolved,
                [
                    "feature f3d:model:feature#shell-1: its removed face pick 201 keeps its native identity: its bounded-face recipe binds 2 faces of the state before the feature, slots [8, 9].",
                    "feature f3d:model:feature#shell-1: its removed face pick 202 keeps its native identity: face slot 99 matches 0 faces of the input state.",
                ]
            );
        } else {
            assert_eq!(unresolved.len(), 2);
            assert!(unresolved.iter().all(
                |msg| msg.ends_with("the decoded design holds no input state for the feature.")
            ));
        }
    }
}
