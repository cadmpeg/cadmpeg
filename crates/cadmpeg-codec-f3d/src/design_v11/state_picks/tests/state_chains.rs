// SPDX-License-Identifier: Apache-2.0
//! The states of a scope that the chains of its evaluations give.

use super::super::{BaseGeometry, PosKey, ScopeMeta, ScopeStates};
use super::*;

#[test]
fn scope_states_uses_first_id_wins_and_respects_max_state_chain_depth() {
    let scope_def = ProductDefinitionId::mint("f3d:doc:product-def#root").unwrap();
    let container_id = ContainerId::mint("f3d:model:timeline#t-root").unwrap();
    let f0 = FeatureId::mint("f3d:model:feature#f0").unwrap();
    let f1 = FeatureId::mint("f3d:model:feature#f1").unwrap();
    let mut ir = CadIr::empty();
    let container: Container = json::from_value(cadmpeg_core::json!({
        "kind": "ordered",
        "value": {
            "id": container_id.as_str(),
            "kind": "timeline",
            "members": [
                Member::Feature(f0.clone()),
                Member::Feature(f1.clone()),
            ],
            "folders": [],
            "rollback": {"kind": "end"}
        }
    }))
    .unwrap();
    ir.design.containers.push(container);
    ir.design.scopes.push(DesignScope {
        definition: scope_def.clone(),
        roots: vec![container_id],
        active_configuration: None,
        active_arrangements: BTreeSet::new(),
        occurrences: BTreeMap::new(),
        current: Vec::new(),
        unproduced: BTreeSet::new(),
        unstated: None,
    });

    let dup_id = EvaluationId::mint("f3d:eval:evaluation#dup").unwrap();
    let child_id = EvaluationId::mint("f3d:eval:evaluation#child").unwrap();
    let face_first = FaceId::mint("f3d:brep:entity#10").unwrap();
    let face_second = FaceId::mint("f3d:brep:entity#11").unwrap();
    let face_child = FaceId::mint("f3d:brep:entity#12").unwrap();
    let dup_pos = Position::After(Member::Feature(f0.clone()));
    let deep_pos = Position::After(Member::Feature(f1.clone()));

    let make_eval =
        |id: EvaluationId, of: Evaluated, base: StateBase, face: Option<FaceId>| Evaluation {
            id,
            scope: scope_def.clone(),
            of,
            configuration: None,
            status: EvaluationStatus::Current,
            content: Some(StateContent {
                base,
                delta: StateDelta {
                    records: Topology {
                        faces: face.into_iter().map(|id| bare_face(id.as_str())).collect(),
                        ..Topology::default()
                    },
                    ..StateDelta::default()
                },
            }),
            native_ref: None,
        };

    ir.design.evaluations.push(make_eval(
        dup_id.clone(),
        Evaluated::Tool(f0.clone()),
        StateBase::Empty,
        Some(face_first.clone()),
    ));
    ir.design.evaluations.push(make_eval(
        dup_id.clone(),
        Evaluated::Tool(f0.clone()),
        StateBase::Empty,
        Some(face_second.clone()),
    ));
    ir.design.evaluations.push(make_eval(
        child_id,
        Evaluated::State(dup_pos.clone()),
        StateBase::Evaluation(dup_id),
        Some(face_child.clone()),
    ));

    let limit = cadmpeg_core::decode::ResourceLimits::default().max_state_chain_depth;
    let chain_len = usize::try_from(limit).unwrap() + 1;
    let mut prev: Option<EvaluationId> = None;
    for step in 0..chain_len {
        let id = EvaluationId::mint(format!("f3d:eval:evaluation#deep-{step}")).unwrap();
        let base = match prev {
            Some(base_id) => StateBase::Evaluation(base_id),
            None => StateBase::Empty,
        };
        let of = if step + 1 == chain_len {
            Evaluated::State(deep_pos.clone())
        } else {
            Evaluated::Tool(f1.clone())
        };
        ir.design
            .evaluations
            .push(make_eval(id.clone(), of, base, None));
        prev = Some(id);
    }

    let base = BaseGeometry::new(&ir.geometry);
    let meta = ScopeMeta::collect(&ir, &scope_def).unwrap();
    let states = ScopeStates::build(
        &base,
        &ir.design.scopes,
        &ir.design.evaluations,
        &scope_def,
        meta,
        &cadmpeg_core::decode::ResourceLimits::default(),
    )
    .unwrap();

    let live_list = states
        .evaluations
        .get(&(PosKey::of(&dup_pos), None))
        .expect("first-wins duplicate base should resolve");
    assert_eq!(live_list.len(), 1);
    let live_faces: BTreeSet<&str> = live_list[0]
        .faces
        .iter()
        .map(|id| states.pool.faces[id].as_str())
        .collect();
    assert_eq!(
        live_faces,
        BTreeSet::from([face_first.as_str(), face_child.as_str()])
    );
    assert!(
        !states
            .evaluations
            .contains_key(&(PosKey::of(&deep_pos), None)),
        "chain deeper than max_state_chain_depth must not resolve"
    );

    let meta = ScopeMeta::collect(&ir, &scope_def).unwrap();
    let raised = cadmpeg_core::decode::ResourceLimits {
        max_state_chain_depth: limit + 1,
        ..cadmpeg_core::decode::ResourceLimits::default()
    };
    let states = ScopeStates::build(
        &base,
        &ir.design.scopes,
        &ir.design.evaluations,
        &scope_def,
        meta,
        &raised,
    )
    .unwrap();
    assert!(states
        .evaluations
        .contains_key(&(PosKey::of(&deep_pos), None)));
}
