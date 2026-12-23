// SPDX-License-Identifier: Apache-2.0
//! Face operands whose slots belong to several bodies, one of them consumed.

use super::*;

const KEPT_FACE: &str = "f3d:brep/a.smbh/brep:entity#25";
const KEPT: i64 = 1;
const CONSUMED: i64 = 2;

fn body_id(slot: i64) -> BodyId {
    BodyId::mint(format!("f3d:brep/a.smbh/brep:entity#{slot}")).unwrap()
}

fn topology(bodies: &[i64], faces: &[i64]) -> Topology {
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
        topology
            .faces
            .push(bare_face(&format!("f3d:brep/a.smbh/brep:entity#{slot}")));
    }
    topology
}

/// The entities of a face pick with the slots 15 and 25 after a join. The
/// first state holds the bodies `first` and face 15. The state before the join
/// holds both bodies and both faces. The state after it holds the kept body
/// and face 25.
fn picked(first: &[i64], consumed: &[i64]) -> Option<Vec<EntityRef>> {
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
        (creator.id.clone(), topology(&[KEPT, CONSUMED], &[15, 25])),
        (join.id.clone(), topology(&[KEPT], &[25])),
    ];
    let (mut ir, definition) = base_ir(
        vec![earlier, creator, join, moved],
        Some((&earlier_id, topology(first, &[15]))),
    );
    for (ordinal, (after, records)) in (2..).zip(later) {
        let mut state = ir.design.evaluations[0].clone();
        state.id = EvaluationId::mint(format!("f3d:eval:evaluation#after-{ordinal}")).unwrap();
        state.of = Evaluated::State(Position::After(Member::Feature(after)));
        state.content.as_mut().unwrap().delta.records = records;
        ir.design.evaluations.push(state);
    }
    let histories = HashMap::from([(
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
    resolve_with_head_consumed(
        &mut ir,
        &records,
        &definition,
        &Inputs {
            scope_histories: &histories,
            body_tails: &[],
            bound_move_faces: &BTreeSet::new(),
        },
        &head_consumed,
        &mut Vec::new(),
        &mut Vec::new(),
    )
    .unwrap();
    let FeatureOperation::MoveFaces(moved) = &ir.design.features[3].definition.operation else {
        panic!("expected move faces");
    };
    let Picks::Named(picks) = &moved.faces.picks else {
        panic!("expected named picks");
    };
    picks.as_slice()[0].resolved.clone()
}

#[test]
fn a_face_of_a_consumed_body_leaves_the_other_faces_of_the_operand() {
    assert_eq!(
        picked(&[KEPT, CONSUMED], &[CONSUMED]),
        Some(vec![EntityRef::Face(FaceId::mint(KEPT_FACE).unwrap())])
    );
}

#[test]
fn a_missing_face_that_no_consumed_body_explains_keeps_the_operand_native() {
    // No body is consumed.
    assert_eq!(picked(&[KEPT, CONSUMED], &[]), None);
    // The consumed body is still in the input state.
    assert_eq!(picked(&[KEPT, CONSUMED], &[KEPT]), None);
    // A state holds the face without the consumed body.
    assert_eq!(picked(&[KEPT], &[CONSUMED]), None);
}
