// SPDX-License-Identifier: Apache-2.0

use std::sync::Arc;

use super::super::{
    BaseGeometry, EntityKind, EntityPool, FastMap, FastSet, LiveState, PagedBits, ScopeMeta,
    ScopeStates, TopoIndex, TopoLayer,
};
use super::*;
use cadmpeg_ir::design::anchored::AnchoredStates as _;

#[test]
fn paged_bits_shares_pages_and_copies_only_mutated_leaf() {
    let mut bits = PagedBits::default();
    assert!(bits.is_empty());
    assert_eq!(bits.len(), 0);
    assert!(!bits.remove(0));

    let samples = [0usize, 1, 63, 64, 4095, 4096, 4097, 8193];
    for &idx in &samples {
        assert!(bits.insert(idx));
        assert!(!bits.insert(idx));
    }
    assert_eq!(bits.len(), samples.len());
    assert_eq!(bits.iter().collect::<Vec<_>>(), samples);
    for &idx in &samples {
        assert!(bits.contains(idx));
    }
    assert!(!bits.contains(65));
    assert!(!bits.contains(12_000));

    let shared = Arc::new(bits);
    let clone_same = Arc::clone(&shared);
    assert!(Arc::ptr_eq(&shared, &clone_same));
    assert!(!clone_same.contains(7000));

    let page0_before = shared.pages[0].as_ref().unwrap();
    let page1_before = shared.pages[1].as_ref().unwrap();
    let mut mutated = (*shared).clone();
    assert!(mutated.insert(4100));
    assert!(Arc::ptr_eq(
        page0_before,
        mutated.pages[0].as_ref().unwrap()
    ));
    assert!(!Arc::ptr_eq(
        page1_before,
        mutated.pages[1].as_ref().unwrap()
    ));
    assert!(!shared.contains(4100));
    assert!(mutated.contains(4100));
    assert_eq!(mutated.len(), samples.len() + 1);

    assert!(mutated.remove(8193));
    assert!(!mutated.remove(8193));
    assert!(mutated.pages[2].is_none());
    assert_eq!(mutated.len(), samples.len());

    let mut other = PagedBits::default();
    other.insert(64);
    other.insert(200);
    other.insert(12_288);
    let mut unioned = (*shared).clone();
    unioned.union_with(&other);
    unioned.union_with(&shared);
    let mut expected: BTreeSet<usize> = samples.into_iter().collect();
    expected.extend([64, 200, 12_288]);
    assert_eq!(unioned.len(), expected.len());
    assert_eq!(
        unioned.iter().collect::<Vec<_>>(),
        expected.into_iter().collect::<Vec<_>>()
    );
}

#[test]
fn scope_states_shares_empty_and_restated_deltas_while_keeping_distinct_state_ptrs() {
    let f1 = feature(
        "f3d:design:feature#1",
        None,
        FeatureOperation::unresolved(OperationFamily::Extrude),
    );
    let f2 = feature(
        "f3d:design:feature#2",
        None,
        FeatureOperation::unresolved(OperationFamily::Extrude),
    );
    let f3 = feature(
        "f3d:design:feature#3",
        None,
        FeatureOperation::unresolved(OperationFamily::Extrude),
    );
    let f1_id = f1.id.clone();
    let f2_id = f2.id.clone();
    let f3_id = f3.id.clone();

    let mut initial = Topology::default();
    initial.faces.push(bare_face("f3d:brep:entity#10"));
    initial.edges.push(bare_edge("f3d:brep:entity#20"));

    let mut restated = Topology::default();
    restated.faces.push(bare_face("f3d:brep:entity#10"));

    let (mut ir, scope_def) = base_ir(vec![f1, f2, f3], Some((&f1_id, initial)));
    ir.design.evaluations.push(Evaluation {
        id: EvaluationId::mint("f3d:eval:evaluation#after-2").unwrap(),
        scope: scope_def.clone(),
        of: Evaluated::State(Position::After(Member::Feature(f2_id.clone()))),
        configuration: None,
        status: EvaluationStatus::Current,
        content: Some(StateContent {
            base: StateBase::Evaluation(EvaluationId::mint("f3d:eval:evaluation#after-1").unwrap()),
            delta: StateDelta::default(),
        }),
        native_ref: None,
    });
    ir.design.evaluations.push(Evaluation {
        id: EvaluationId::mint("f3d:eval:evaluation#after-3").unwrap(),
        scope: scope_def.clone(),
        of: Evaluated::State(Position::After(Member::Feature(f3_id.clone()))),
        configuration: None,
        status: EvaluationStatus::Current,
        content: Some(StateContent {
            base: StateBase::Evaluation(EvaluationId::mint("f3d:eval:evaluation#after-2").unwrap()),
            delta: StateDelta {
                records: restated,
                ..StateDelta::default()
            },
        }),
        native_ref: None,
    });

    let base = BaseGeometry::new(&ir.geometry);
    let meta = ScopeMeta::collect(&ir, &scope_def).unwrap();
    let states = ScopeStates::build(
        &base,
        &ir.design.scopes,
        &ir.design.evaluations,
        &scope_def,
        meta,
    )
    .unwrap();

    let s1 = states
        .of_feature(&f2_id)
        .anchored(&Anchor::Pinned(Position::After(Member::Feature(f1_id))));
    let s2 = states
        .of_feature(&f3_id)
        .anchored(&Anchor::Pinned(Position::After(Member::Feature(
            f2_id.clone(),
        ))));
    let s3 = states
        .of_feature(&f3_id)
        .anchored(&Anchor::Pinned(Position::After(Member::Feature(
            f3_id.clone(),
        ))));
    assert_eq!(s1.len(), 1);
    assert_eq!(s2.len(), 1);
    assert_eq!(s3.len(), 1);

    assert!(Arc::ptr_eq(&s1[0].bodies, &s2[0].bodies));
    assert!(Arc::ptr_eq(&s1[0].faces, &s2[0].faces));
    assert!(Arc::ptr_eq(&s1[0].edges, &s2[0].edges));
    assert!(Arc::ptr_eq(&s1[0].vertices, &s2[0].vertices));
    assert!(Arc::ptr_eq(&s2[0].faces, &s3[0].faces));
    assert!(Arc::ptr_eq(&s2[0].edges, &s3[0].edges));

    assert!(!std::ptr::eq(s1[0], s2[0]));
    assert!(!std::ptr::eq(s2[0], s3[0]));
    assert!(states.slot_in_other_state(&[s1[0]], "", None, EntityKind::Face, 10));
    assert!(!states.slot_in_other_state(&[s1[0], s2[0], s3[0]], "", None, EntityKind::Face, 10));
}

#[test]
fn entity_pool_slot_index_matches_brute_force_scan() {
    let face_ids = [
        "f3d:brep:entity#7",
        "f3d:brep/a.smbh/brep:entity#7",
        "f3d:brep/b.smbh/brep:entity#7",
        "f3d:part.f3d@brep:entity#7",
        "f3d:part.f3d@brep/a.smbh/brep:entity#7",
        "f3d:brep:entity#42",
        "f3d:brep:entity#not-a-number",
    ];
    let edge_ids = [
        "f3d:brep:entity#11",
        "f3d:brep/a.smbh/brep:entity#11",
        "f3d:part.f3d@brep:entity#11",
        "f3d:brep:entity#12",
        "f3d:brep:other#11",
    ];

    let mut pool = EntityPool::default();
    let mut state_a = LiveState::default();
    let mut state_b = LiveState::default();

    for (i, id) in face_ids.iter().enumerate() {
        let idx = pool.intern_face(&FaceId::mint(*id).unwrap());
        if i % 2 == 0 {
            Arc::make_mut(&mut state_a.faces).insert(idx);
        }
        if i >= 2 {
            Arc::make_mut(&mut state_b.faces).insert(idx);
        }
    }
    for (i, id) in edge_ids.iter().enumerate() {
        let idx = pool.intern_edge(&EdgeId::mint(*id).unwrap());
        if i < 3 {
            Arc::make_mut(&mut state_a.edges).insert(idx);
        }
        if i == 1 || i == 2 {
            Arc::make_mut(&mut state_b.edges).insert(idx);
        }
    }

    let body_id = BodyId::mint("f3d:brep:entity#3").unwrap();
    let body_idx = pool.intern_body(&body_id);
    Arc::make_mut(&mut state_a.bodies).insert(body_idx);

    let vertex_id = cadmpeg_ir::ids::VertexId::mint("f3d:brep:entity#5").unwrap();
    let vertex_idx = pool.intern_vertex(&vertex_id);
    Arc::make_mut(&mut state_a.vertices).insert(vertex_idx);

    let empty_layer = TopoLayer::default();
    let states = ScopeStates {
        pool,
        topo: TopoIndex::new(&empty_layer),
        owned_features: FastSet::default(),
        entering: FastMap::default(),
        rollbacks: FastMap::default(),
        order: crate::design_v11::read::FeatureOrder::new(&[]),
        configurations: vec![None],
        active_configuration: None,
        stateless: FastSet::default(),
        extents: FastMap::default(),
        current_union: None,
        evaluations: FastMap::default(),
    };

    let cases = [
        ("", None),
        ("", Some("a.smbh")),
        ("", Some("b.smbh")),
        ("part.f3d@", None),
        ("part.f3d@", Some("a.smbh")),
    ];
    for (prefix, source) in cases {
        for slot in [3, 5, 7, 11, 12, 42, 99] {
            for kind in [
                EntityKind::Body,
                EntityKind::Face,
                EntityKind::Edge,
                EntityKind::Vertex,
            ] {
                let stored = [&state_a, &state_b];
                let count = match kind {
                    EntityKind::Body => states.pool.bodies.len(),
                    EntityKind::Face => states.pool.faces.len(),
                    EntityKind::Edge => states.pool.edges.len(),
                    EntityKind::Vertex => states.pool.vertices.len(),
                };
                let expected_count = (0..count)
                    .filter(|&idx| {
                        entity_matches_slot(states.pool.entity_str(kind, idx), prefix, source, slot)
                            && stored.iter().any(|state| state.set(kind).contains(idx))
                    })
                    .count();
                assert_eq!(
                    states.slot_entities(&stored, prefix, source, kind, slot),
                    expected_count
                );
                let expected_match = {
                    let mut iter = (0..count).filter(|&idx| {
                        state_a.set(kind).contains(idx)
                            && entity_matches_slot(
                                states.pool.entity_str(kind, idx),
                                prefix,
                                source,
                                slot,
                            )
                    });
                    iter.next().and_then(|only| {
                        (iter.next().is_none() && state_b.set(kind).contains(only))
                            .then(|| states.pool.entity_ref(kind, only))
                    })
                };
                assert_eq!(
                    states.match_slot(&stored, prefix, source, kind, slot),
                    expected_match
                );
            }
            let stored = [&state_a, &state_b];
            let mut expected_edges: Vec<EntityRef> = (0..states.pool.edges.len())
                .filter(|&idx| {
                    state_a.edges.contains(idx)
                        && state_b.edges.contains(idx)
                        && entity_matches_slot(
                            states.pool.edges[idx].as_str(),
                            prefix,
                            source,
                            slot,
                        )
                })
                .map(|idx| EntityRef::Edge(states.pool.edges[idx].clone()))
                .collect();
            expected_edges.sort();
            expected_edges.dedup();
            assert_eq!(
                states.edge_slot_candidates(&stored, prefix, source, slot),
                expected_edges
            );
            let expected_other = (0..states.pool.edges.len()).any(|idx| {
                entity_matches_slot(states.pool.edges[idx].as_str(), prefix, source, slot)
                    && !stored.iter().any(|state| state.edges.contains(idx))
            });
            assert_eq!(
                states.edge_slot_in_other_state(&stored, prefix, source, slot),
                expected_other
            );
        }
    }
}
