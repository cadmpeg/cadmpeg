// SPDX-License-Identifier: Apache-2.0
//! Face operands whose slots belong to several bodies, one of them consumed or
//! a working body of the modeling kernel.

use cadmpeg_ir::ids::{RegionId, ShellId};
use cadmpeg_ir::topology::{Region, Shell};

use super::*;

const KEPT_FACE: &str = "f3d:brep/a.smbh/brep:entity#25";
const KEPT: i64 = 1;
const CONSUMED: i64 = 2;

fn body_id(slot: i64) -> BodyId {
    BodyId::mint(format!("f3d:brep/a.smbh/brep:entity#{slot}")).unwrap()
}

fn topology(bodies: &[i64], faces: &[i64], owner: impl Fn(i64) -> Option<i64>) -> Topology {
    let mut topology = Topology::default();
    for slot in bodies {
        let mut body = cadmpeg_ir::examples::unit_cube()
            .unwrap()
            .geometry
            .bodies
            .remove(0);
        body.id = body_id(*slot);
        topology.bodies.push(body);
    }
    for slot in faces {
        let mut face = bare_face(&format!("f3d:brep/a.smbh/brep:entity#{slot}"));
        if let Some(body) = owner(*slot) {
            let shell =
                ShellId::mint(format!("f3d:brep/a.smbh/brep:entity#{}", 100 + body)).unwrap();
            let region =
                RegionId::mint(format!("f3d:brep/a.smbh/brep:entity#{}", 200 + body)).unwrap();
            face.shell = shell.clone();
            if topology.shells.iter().all(|held| held.id != shell) {
                topology.regions.push(Region::new(
                    region.clone(),
                    body_id(body),
                    vec![shell.clone()],
                ));
                topology.shells.push(Shell::new(shell, region));
            }
        }
        topology.faces.push(face);
    }
    topology
}

#[derive(Debug, PartialEq)]
struct Outcome {
    resolved: Option<Vec<EntityRef>>,
    exactness: Option<Exactness>,
    assumed: Vec<String>,
}

fn picked(first: &[i64], consumed: &[i64], owners: &[i64]) -> Outcome {
    picked_from(&[15, 25], first, (consumed, &[]), owners)
}

/// The pick of an operand with the slots 15 and 25 where the states hold
/// `faces` and omit the `working` bodies.
fn picked_from(
    faces: &[i64],
    first: &[i64],
    (consumed, working): (&[i64], &[&str]),
    owners: &[i64],
) -> Outcome {
    let owned_by = |owner: Option<&i64>| {
        let owner = owner.copied();
        move |face: i64| owner.map(|owner| if face == 15 { owner } else { KEPT })
    };
    let extrude = |id: &str| {
        feature(
            id,
            None,
            FeatureOperation::unresolved(OperationFamily::Extrude),
        )
    };
    let earlier = extrude("f3d:model:feature#earlier");
    let creator = extrude("f3d:model:feature#creator");
    let join = extrude("f3d:model:feature#join");
    let scope = scope_at(DesignFeatureKind::MoveFace, SCOPE);
    let moved = feature(
        "f3d:model:feature#move",
        Some(&scope.id),
        json::from_value(cadmpeg_core::json!({
            "kind": "move_faces",
            "value": {
                "faces": {
                    "at": {"kind": "input"},
                    "picks": {"kind": "named", "value": [{
                        "target": {"kind": "native", "value": {}},
                        "native": {"codec": "f3d", "value": {"kind": "integers", "value": [101]}}
                    }]}
                },
                "transformation": {"steps": []},
                "native_options": {},
                "source_settings": {}
            }
        }))
        .unwrap(),
    );
    let earlier_id = earlier.id.clone();
    let later = [
        (
            creator.id.clone(),
            topology(&[KEPT, CONSUMED], faces, owned_by(owners.last())),
        ),
        (
            join.id.clone(),
            topology(&[KEPT], &[25], owned_by(owners.last())),
        ),
    ];
    let (mut ir, definition) = base_ir(
        vec![earlier, creator, join, moved],
        Some((
            &earlier_id,
            topology(first, &faces[..faces.len() - 1], owned_by(owners.first())),
        )),
    );
    for (ordinal, (after, records)) in (2..).zip(later) {
        let mut state = ir.design.evaluations[0].clone();
        state.id = EvaluationId::mint(format!("f3d:eval:evaluation#after-{ordinal}")).unwrap();
        state.of = Evaluated::State(Position::After(Member::Feature(after)));
        state.content.as_mut().unwrap().delta.records = records;
        ir.design.evaluations.push(state);
    }
    let histories = crate::test_support::history::settled_histories([(
        scope.id.clone(),
        "f3d:asset/Breps.BlobParts/BREP.a.smbh:asm-history#1".to_owned(),
    )]);
    let records = Records {
        design_parameter_scopes: vec![scope],
        design_face_operands: vec![face_operand(101, 0, vec![15, 25])],
        ..Records::default()
    };
    let head_consumed = consumed
        .iter()
        .map(|slot| {
            let key = u64::try_from(*slot).unwrap();
            (("BREP.a.smbh".to_owned(), key), body_id(*slot))
        })
        .collect();
    let mut marks = Vec::new();
    let mut losses = Vec::new();
    let head_working = working
        .iter()
        .map(|id| BodyId::mint(*id).unwrap())
        .collect();
    resolve_request(
        &mut ir,
        &records,
        &super::super::ScopePickRequest {
            scope_definition: &definition,
            inputs: Inputs {
                scope_histories: &histories,
                body_tails: &[],
                bound_move_faces: &BTreeSet::new(),
            },
            head_consumed: &head_consumed,
            head_working: &head_working,
            placed_sources: &BTreeSet::new(),
        },
        &mut marks,
        &mut losses,
    )
    .unwrap();
    let FeatureOperation::MoveFaces(moved) = &ir.design.features[3].definition.operation else {
        panic!("expected move faces");
    };
    let Picks::Named(picks) = &moved.faces.picks else {
        panic!("expected named picks");
    };
    Outcome {
        resolved: picks.as_slice()[0].resolved.clone(),
        exactness: marks
            .iter()
            .find(|mark| mark.field.ends_with(".0.resolved"))
            .map(|mark| mark.exactness),
        assumed: losses
            .into_iter()
            .filter(|loss| {
                [
                    F3dLossCode::FeatureConsumedBodySlotAssumed.kind(),
                    F3dLossCode::FeatureWorkingBodySlotAssumed.kind(),
                ]
                .contains(&loss.code)
            })
            .map(|loss| loss.message)
            .collect(),
    }
}

fn native() -> Outcome {
    Outcome {
        resolved: None,
        exactness: None,
        assumed: Vec::new(),
    }
}

#[test]
fn a_face_that_a_consumed_body_owns_leaves_the_other_faces_of_the_operand() {
    let kept = Outcome {
        resolved: Some(vec![EntityRef::Face(FaceId::mint(KEPT_FACE).unwrap())]),
        exactness: Some(Exactness::Derived),
        assumed: Vec::new(),
    };
    assert_eq!(picked(&[KEPT, CONSUMED], &[CONSUMED], &[CONSUMED]), kept);
    assert_eq!(picked(&[KEPT], &[CONSUMED], &[CONSUMED]), kept);
}

#[test]
fn a_missing_face_of_the_kept_body_keeps_the_operand_native() {
    assert_eq!(picked(&[KEPT, CONSUMED], &[CONSUMED], &[KEPT]), native());
}

#[test]
fn a_missing_face_without_one_owner_is_assumed_to_leave_with_the_consumed_body() {
    for owners in [&[][..], &[CONSUMED, KEPT][..], &[KEPT, CONSUMED][..]] {
        let outcome = picked(&[KEPT, CONSUMED], &[CONSUMED], owners);
        assert_eq!(
            outcome.resolved,
            Some(vec![EntityRef::Face(FaceId::mint(KEPT_FACE).unwrap())])
        );
        assert_eq!(outcome.exactness, Some(Exactness::Inferred));
        let [message] = outcome.assumed.as_slice() else {
            panic!("one loss: {:?}", outcome.assumed);
        };
        assert!(
            message.starts_with("feature f3d:model:feature#move:")
                && message.contains("omits the slots 15 of"),
            "{message}"
        );
    }
}

#[test]
fn a_face_that_no_state_holds_is_assumed_to_belong_to_a_working_body_of_the_same_brep() {
    let working = "f3d:brep/a.smbh/brep:entity#3";
    let outcome = picked_from(&[25], &[KEPT], (&[], &[working]), &[KEPT]);
    assert_eq!(
        outcome.resolved,
        Some(vec![EntityRef::Face(FaceId::mint(KEPT_FACE).unwrap())])
    );
    assert_eq!(outcome.exactness, Some(Exactness::Inferred));
    let [message] = outcome.assumed.as_slice() else {
        panic!("one loss: {:?}", outcome.assumed);
    };
    assert!(
        message.contains("omits the slots 15 of") && message.contains("a working body"),
        "{message}"
    );

    for working in [&[][..], &["f3d:brep/b.smbh/brep:entity#3"][..]] {
        let outcome = picked_from(&[25], &[KEPT], (&[], working), &[KEPT]);
        assert_eq!(outcome, native());
    }
    let outcome = picked_from(&[15, 25], &[KEPT, CONSUMED], (&[], &[working]), &[KEPT]);
    assert_eq!(outcome, native());
}

#[test]
fn a_missing_face_that_no_consumed_body_explains_keeps_the_operand_native() {
    assert_eq!(picked(&[KEPT, CONSUMED], &[], &[]), native());
    assert_eq!(picked(&[KEPT, CONSUMED], &[KEPT], &[]), native());
    assert_eq!(picked(&[KEPT, CONSUMED], &[KEPT], &[KEPT]), native());
    assert_eq!(picked(&[KEPT], &[CONSUMED], &[]), native());
}
