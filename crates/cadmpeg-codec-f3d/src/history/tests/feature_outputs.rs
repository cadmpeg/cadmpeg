// SPDX-License-Identifier: Apache-2.0

use crate::design::scope_histories::ScopeHistories;
use crate::test_support::history::bodies_topology;
use cadmpeg_ir::ids::BodyId;

use crate::test_support::producers::{FeatureRow, Made};

fn active_body() -> cadmpeg_ir::topology::Body {
    let mut body = cadmpeg_ir::examples::unit_cube()
        .unwrap()
        .geometry
        .bodies
        .remove(0);
    body.id = cadmpeg_ir::ids::BodyId::mint("f3d:brep:entity#1").unwrap();
    body
}

pub(super) fn base_feature() -> FeatureRow {
    FeatureRow {
        outputs: vec![
            BodyId::mint("test:model:body#2").unwrap(),
            BodyId::mint("test:model:body#1").unwrap(),
        ],
        ..FeatureRow::new("test:model:feature#feature", "native:scope")
    }
}

pub(super) fn state(
    state_id: i64,
    node_index: i64,
    next_ref: Option<i64>,
    topology: cadmpeg_f3d_native::history_records::AsmHistoricalTopology,
) -> crate::test_support::history::State {
    (
        cadmpeg_f3d_native::history_records::AsmDeltaState {
            next_ref,
            node_index,
            ..crate::test_support::history::delta_state(
                format!("f3d:asm-delta-state#{state_id}"),
                "f3d:asm-history#1",
                state_id,
            )
        },
        Some(topology),
        Vec::new(),
    )
}

pub(super) fn scope_between(
    state_id: i64,
    previous_state_id: i64,
) -> cadmpeg_f3d_native::records::feature::scope::DesignParameterScope {
    use cadmpeg_f3d_native::records::feature::scope::{DesignFeatureKind, DesignParameterScope};
    let mut scope = DesignParameterScope::try_empty(
        &format!("f3d:Design/BulkStream.dat:design-parameter-scope#{state_id}"),
        DesignFeatureKind::BaseFeature,
        1,
    )
    .unwrap();
    scope
        .try_edit(|draft| {
            draft.history_state_id = Some(state_id);
            draft.previous_history_state_id = Some(previous_state_id);
            draft.layout_fixture_tail();
        })
        .unwrap();
    scope
}

fn output_binding_inputs() -> (
    FeatureRow,
    cadmpeg_f3d_native::records::feature::scope::DesignParameterScope,
    cadmpeg_f3d_native::history_records::AsmHistory,
    cadmpeg_ir::topology::Body,
) {
    use cadmpeg_f3d_native::history_records::AsmHistoricalTopology;
    let mut feature = base_feature();
    let scope = scope_between(1, 0);
    feature.native_ref = Some(scope.id.clone());
    let current_topology = bodies_topology(&[1]);
    let history = crate::test_support::history::history(
        "f3d:asm-history#1".into(),
        0,
        None,
        false,
        vec![
            state(1, 1, Some(0), current_topology),
            state(0, 0, None, AsmHistoricalTopology::default()),
        ],
    );
    (feature, scope, history, active_body())
}

#[test]
fn split_outputs_bind_across_complete_transition_chains() {
    let mut feature = base_feature();
    feature.outputs.clear();
    let mut scope = scope_between(3, 0);
    scope
        .try_edit(|draft| {
            draft.payload = cadmpeg_f3d_native::records::feature::scope::DesignFeatureKind::Split
                .try_into()
                .unwrap();
        })
        .unwrap();
    feature.native_ref = Some(scope.id.clone());
    let history = crate::test_support::history::history(
        "f3d:asm-history#1".into(),
        0,
        None,
        false,
        vec![
            state(3, 3, Some(2), bodies_topology(&[1])),
            state(2, 2, Some(1), bodies_topology(&[])),
            state(1, 1, Some(0), bodies_topology(&[])),
            state(0, 0, None, bodies_topology(&[])),
        ],
    );
    let body = active_body();
    let mut complete = feature.clone();
    let losses = crate::test_support::producers::bind_feature_outputs(
        std::slice::from_mut(&mut complete),
        std::slice::from_ref(&scope),
        &mut [history.clone()],
        std::slice::from_ref(&body),
        &Default::default(),
        None,
    )
    .unwrap()
    .losses;
    assert_eq!(complete.outputs, [body.id.clone()]);
    assert!(!losses
        .iter()
        .any(|loss| loss.code == crate::loss::F3dLossCode::FeatureOutputStateChainUnbound.kind()));
    let mut incomplete = history.clone();
    incomplete.states_mut()[1].transition = None;
    let losses = crate::test_support::producers::bind_feature_outputs(
        std::slice::from_mut(&mut feature),
        std::slice::from_ref(&scope),
        &mut [incomplete],
        std::slice::from_ref(&body),
        &Default::default(),
        None,
    )
    .unwrap()
    .losses;
    assert!(feature.outputs.is_empty());
    assert!(losses
        .iter()
        .any(|loss| loss.code == crate::loss::F3dLossCode::FeatureOutputStateChainUnbound.kind()));
    let losses = crate::test_support::producers::bind_feature_outputs(
        std::slice::from_mut(&mut feature),
        &[scope],
        &mut [history.clone(), history],
        &[body],
        &Default::default(),
        None,
    )
    .unwrap()
    .losses;
    assert!(feature.outputs.is_empty());
    assert!(losses
        .iter()
        .any(|loss| loss.code == crate::loss::F3dLossCode::FeatureOutputStateChainUnbound.kind()));
}

#[test]
fn split_output_chains_require_unique_bound_acyclic_states() {
    let resolves =
        |history: &cadmpeg_f3d_native::history_records::AsmHistory, current, previous| {
            super::super::output_chain::OutputChain::resolve(
                std::slice::from_ref(history),
                current,
                previous,
                None,
            )
            .is_some()
        };
    let history = crate::test_support::history::history(
        "f3d:asm-history#1".into(),
        0,
        None,
        false,
        vec![
            state(3, 3, Some(2), bodies_topology(&[1])),
            state(2, 2, Some(1), bodies_topology(&[])),
            state(1, 1, Some(0), bodies_topology(&[])),
            state(0, 0, None, bodies_topology(&[])),
        ],
    );
    assert!(resolves(&history, 3, 0));
    assert!(!resolves(&history, 3, 3));
    for mutation in 0..5 {
        let mut changed = history.clone();
        match mutation {
            0 => {
                changed.states_mut().remove(1);
            }
            1 => {
                let duplicate = changed.states()[1].clone();
                changed.states_mut().push(duplicate);
            }
            2 => {
                changed.states_mut()[1].transition = None;
            }
            3 => {
                changed.states_mut()[1].next_ref = Some(3);
                changed.states_mut()[1]
                    .transition
                    .as_mut()
                    .unwrap()
                    .previous_state_id = Some(3);
            }
            4 => {
                changed.states_mut()[1].next_ref = Some(0);
            }
            _ => panic!("unexpected branch"),
        }
        assert!(!resolves(&changed, 3, 0), "{mutation}");
    }
}

fn native_base_feature() -> (
    FeatureRow,
    cadmpeg_f3d_native::records::feature::scope::DesignParameterScope,
    cadmpeg_f3d_native::history_records::AsmHistory,
    cadmpeg_ir::topology::Body,
) {
    let (mut feature, scope, history, body) = output_binding_inputs();
    feature.outputs.clear();
    (feature, scope, history, body)
}

fn history_in_source(
    source: &str,
    bodies: &[i64],
) -> cadmpeg_f3d_native::history_records::AsmHistory {
    let stream = format!("f3d:asset/Breps.BlobParts/BREP.{source}");
    let id = format!("{stream}:asm-history#1");
    let mut states = vec![
        state(1, 1, Some(0), bodies_topology(bodies)),
        state(0, 0, None, bodies_topology(&[])),
    ];
    for (state, _, _) in &mut states {
        state.id = format!("{stream}:asm-delta-state#{}", state.state_id);
        state.parent = id.clone();
    }
    crate::test_support::history::history(id, 0, None, false, states)
}

#[test]
fn the_changed_slots_without_an_active_body_keep_the_ids_of_their_history_blob() {
    let mut active = active_body();
    active.id = BodyId::mint("f3d:brep/first.smbh/brep:entity#1").unwrap();
    let mut other = active_body();
    other.id = BodyId::mint("f3d:brep/second.smbh/brep:entity#2").unwrap();
    let (mut feature, scope, _, _) = native_base_feature();
    let bound = crate::test_support::producers::bind_feature_outputs(
        std::slice::from_mut(&mut feature),
        std::slice::from_ref(&scope),
        &mut [history_in_source("first.smbh", &[1, 2, 3])],
        &[active.clone(), other],
        &Default::default(),
        None,
    )
    .unwrap();
    let unbound =
        [2, 3].map(|slot| BodyId::mint(format!("f3d:brep/first.smbh/brep:entity#{slot}")).unwrap());
    assert_eq!(
        *bound.made.of(&scope.id),
        crate::design::made::Made::Changed {
            bodies: vec![active.id],
            unbound: unbound.to_vec(),
            inactive: false,
        }
    );
}

#[test]
fn stored_body_scope_qualifies_body_slots_by_history_blob() {
    let mut first = active_body();
    first.id = cadmpeg_ir::ids::BodyId::mint("f3d:brep/first.smbh/brep:entity#1").unwrap();
    let mut second = active_body();
    second.id = cadmpeg_ir::ids::BodyId::mint("f3d:brep/second.smbh/brep:entity#1").unwrap();
    for (source, expected) in [("first.smbh", &first), ("second.smbh", &second)] {
        for bodies in [
            [first.clone(), second.clone()],
            [second.clone(), first.clone()],
        ] {
            let (mut feature, scope, _, _) = native_base_feature();
            crate::test_support::producers::bind_feature_outputs(
                std::slice::from_mut(&mut feature),
                std::slice::from_ref(&scope),
                &mut [history_in_source(source, &[1])],
                &bodies,
                &Default::default(),
                None,
            )
            .unwrap();
            assert_eq!(feature.outputs, [expected.id.clone()]);
        }
    }
}

fn solid_box_topology(
    body: i64,
    min_pt: cadmpeg_ir::math::Point3,
    max_pt: cadmpeg_ir::math::Point3,
) -> cadmpeg_f3d_native::history_records::AsmHistoricalTopology {
    use cadmpeg_f3d_native::history_records::{
        AsmHistoricalCarrierBinding, AsmHistoricalCoedge, AsmHistoricalEdge, AsmHistoricalPoint,
        AsmHistoricalRelation, AsmHistoricalTopology,
    };
    AsmHistoricalTopology {
        bodies: vec![body].into(),
        regions: vec![2].into(),
        shells: vec![3].into(),
        faces: vec![4].into(),
        body_regions: vec![AsmHistoricalRelation {
            owner_ref: body,
            member_refs: vec![2],
        }]
        .into(),
        region_shells: vec![AsmHistoricalRelation {
            owner_ref: 2,
            member_refs: vec![3],
        }]
        .into(),
        shell_faces: vec![AsmHistoricalRelation {
            owner_ref: 3,
            member_refs: vec![4],
        }]
        .into(),
        face_loops: vec![AsmHistoricalRelation {
            owner_ref: 4,
            member_refs: vec![5],
        }]
        .into(),
        loop_coedges: vec![AsmHistoricalRelation {
            owner_ref: 5,
            member_refs: vec![6, 7],
        }]
        .into(),
        coedge_topology: vec![
            AsmHistoricalCoedge {
                coedge: 6,
                owner_loop: 5,
                edge: 8,
                next: 7,
                previous: 7,
                radial_next: 7,
            },
            AsmHistoricalCoedge {
                coedge: 7,
                owner_loop: 5,
                edge: 8,
                next: 6,
                previous: 6,
                radial_next: 6,
            },
        ]
        .into(),
        edge_vertices: vec![AsmHistoricalEdge {
            edge: 8,
            start_vertex: 10,
            end_vertex: 11,
        }]
        .into(),
        vertex_points: vec![
            AsmHistoricalCarrierBinding {
                entity: 10,
                carrier: 20,
            },
            AsmHistoricalCarrierBinding {
                entity: 11,
                carrier: 21,
            },
        ]
        .into(),
        point_positions: vec![
            AsmHistoricalPoint {
                point: 20,
                position: min_pt,
            },
            AsmHistoricalPoint {
                point: 21,
                position: max_pt,
            },
        ]
        .into(),
        ..AsmHistoricalTopology::default()
    }
}

#[test]
fn is_solid_historical_body_single_face_solid_and_sheet_closure() {
    use cadmpeg_f3d_native::history_records::{
        AsmHistoricalCoedge, AsmHistoricalRelation, AsmHistoricalTopology,
    };
    use cadmpeg_ir::math::Point3;

    let closed_solid =
        solid_box_topology(1, Point3::new(0.0, 0.0, 0.0), Point3::new(1.0, 1.0, 1.0));
    assert_eq!(
        cadmpeg_f3d_native::history_records::body_index::CompleteBodyIndex::new(&closed_solid)
            .complete_solid_kind(1),
        Some(cadmpeg_ir::topology::BodyKind::Solid)
    );

    let open_sheet = AsmHistoricalTopology {
        bodies: vec![1].into(),
        regions: vec![2].into(),
        shells: vec![3].into(),
        faces: vec![4, 5].into(),
        body_regions: vec![AsmHistoricalRelation {
            owner_ref: 1,
            member_refs: vec![2],
        }]
        .into(),
        region_shells: vec![AsmHistoricalRelation {
            owner_ref: 2,
            member_refs: vec![3],
        }]
        .into(),
        shell_faces: vec![AsmHistoricalRelation {
            owner_ref: 3,
            member_refs: vec![4, 5],
        }]
        .into(),
        face_loops: vec![AsmHistoricalRelation {
            owner_ref: 4,
            member_refs: vec![6],
        }]
        .into(),
        loop_coedges: vec![AsmHistoricalRelation {
            owner_ref: 6,
            member_refs: vec![7],
        }]
        .into(),
        coedge_topology: vec![AsmHistoricalCoedge {
            coedge: 7,
            owner_loop: 6,
            edge: 8,
            next: 7,
            previous: 7,
            radial_next: 7,
        }]
        .into(),
        ..AsmHistoricalTopology::default()
    };
    assert_ne!(
        cadmpeg_f3d_native::history_records::body_index::CompleteBodyIndex::new(&open_sheet)
            .complete_solid_kind(1),
        Some(cadmpeg_ir::topology::BodyKind::Solid)
    );
}

#[test]
fn feature_outputs_follow_bound_history_when_numeric_states_repeat() {
    let mut first = active_body();
    first.id = cadmpeg_ir::ids::BodyId::mint("f3d:brep/first.smbh/brep:entity#1").unwrap();
    let mut second = active_body();
    second.id = cadmpeg_ir::ids::BodyId::mint("f3d:brep/second.smbh/brep:entity#1").unwrap();
    for (source, expected) in [("first.smbh", &first), ("second.smbh", &second)] {
        for reversed in [false, true] {
            let (mut feature, scope, _, _) = native_base_feature();
            let selected = history_in_source(source, &[1]).id;
            let bindings =
                crate::test_support::history::settled_histories([(scope.id.clone(), selected)]);
            let mut histories = vec![
                history_in_source("first.smbh", &[1]),
                history_in_source("second.smbh", &[1]),
            ];
            let mut bodies = vec![first.clone(), second.clone()];
            if reversed {
                histories.reverse();
                bodies.reverse();
            }
            let losses = crate::test_support::producers::bind_feature_outputs(
                std::slice::from_mut(&mut feature),
                &[scope],
                &mut histories,
                &bodies,
                &bindings,
                None,
            )
            .unwrap()
            .losses;
            assert_eq!(feature.outputs, [expected.id.clone()]);
            assert!(!losses.iter().any(|loss| {
                loss.code == crate::loss::F3dLossCode::FeatureOutputStateChainUnbound.kind()
                    || loss.code == crate::loss::F3dLossCode::FeatureOutputBodyUnbound.kind()
            }));
        }
    }
}

#[test]
fn feature_output_body_namespace_refusal_has_a_loss() {
    let (mut feature, scope, _, mut body) = native_base_feature();
    body.id = cadmpeg_ir::ids::BodyId::mint("f3d:brep/other.smbh/brep:entity#1").unwrap();
    let losses = crate::test_support::producers::bind_feature_outputs(
        std::slice::from_mut(&mut feature),
        &[scope],
        &mut [history_in_source("selected.smbh", &[1])],
        &[body],
        &Default::default(),
        None,
    )
    .unwrap()
    .losses;
    assert!(feature.outputs.is_empty());
    assert!(losses
        .iter()
        .any(|loss| { loss.code == crate::loss::F3dLossCode::FeatureOutputBodyUnbound.kind() }));
}

mod ordinal_selectors;
mod stored_results;
mod unbound_states;

#[test]
fn base_feature_output_blob_selects_its_complete_output_chain() {
    let (mut feature, scope, mut history, mut body) = output_binding_inputs();
    body.id = cadmpeg_ir::ids::BodyId::mint("f3d:brep/selected.smbh/brep:entity#1").unwrap();
    feature.made = Made::Stored(vec![body.id.clone()]);
    history.id = "f3d:Breps.BlobParts/BREP.selected.smbh:asm-history#1".into();
    let mut other = history.clone();
    other.id = "f3d:Breps.BlobParts/BREP.other.smbh:asm-history#1".into();
    let losses = crate::test_support::producers::bind_feature_outputs(
        std::slice::from_mut(&mut feature),
        &[scope],
        &mut [other, history],
        std::slice::from_ref(&body),
        &Default::default(),
        None,
    )
    .unwrap()
    .losses;
    assert!(!losses.iter().any(|note| {
        note.code == crate::loss::F3dLossCode::FeatureOutputStateChainUnbound.kind()
    }));
    assert_eq!(feature.outputs, [body.id]);
}

#[test]
fn combine_deletes_solid_rejects_duplicate_and_shared_owner_relations() {
    use cadmpeg_f3d_native::history_records::{
        AsmHistoricalCoedge, AsmHistoricalRelation, AsmHistoricalTopology,
    };

    let relation = |owner_ref, member_refs| AsmHistoricalRelation {
        owner_ref,
        member_refs,
    };
    let valid_before = AsmHistoricalTopology {
        bodies: vec![7].into(),
        regions: vec![8].into(),
        shells: vec![9].into(),
        faces: vec![10].into(),
        loops: vec![11].into(),
        coedges: vec![12, 13].into(),
        edges: vec![14].into(),
        body_regions: vec![relation(7, vec![8])].into(),
        region_shells: vec![relation(8, vec![9])].into(),
        shell_faces: vec![relation(9, vec![10])].into(),
        face_loops: vec![relation(10, vec![11])].into(),
        loop_coedges: vec![relation(11, vec![12, 13])].into(),
        coedge_topology: vec![
            AsmHistoricalCoedge {
                coedge: 12,
                owner_loop: 11,
                edge: 14,
                next: 13,
                previous: 13,
                radial_next: 13,
            },
            AsmHistoricalCoedge {
                coedge: 13,
                owner_loop: 11,
                edge: 14,
                next: 12,
                previous: 12,
                radial_next: 12,
            },
        ]
        .into(),
        ..Default::default()
    };
    let scope = scope_between(1, 0);
    let build_history = |before: AsmHistoricalTopology| {
        crate::test_support::history::history(
            "f3d:asm-history#1".into(),
            0,
            None,
            false,
            vec![
                state(1, 1, Some(0), AsmHistoricalTopology::default()),
                state(0, 0, None, before),
            ],
        )
    };
    let check_history = |history| {
        super::super::feature_outputs::combine_deletes_solid(
            &scope,
            &[history],
            &ScopeHistories::default(),
        )
    };
    let valid_history = build_history(valid_before.clone());
    assert_eq!(check_history(valid_history.clone()), Some(true));

    let mut dup_history = valid_history;
    dup_history.states_mut()[1]
        .transition
        .as_mut()
        .unwrap()
        .rows
        .shell_faces
        .set
        .push(relation(9, vec![10]));
    assert_eq!(check_history(dup_history), None);

    let mut shared_face = valid_before;
    shared_face.shells.push(99);
    shared_face.shell_faces.push(relation(99, vec![10]));
    assert_eq!(check_history(build_history(shared_face)), None);
}

#[test]
fn combine_deletes_solid_admits_loopless_closed_sphere_solid() {
    use cadmpeg_f3d_native::history_records::{
        AsmHistoricalCarrierBinding, AsmHistoricalRelation, AsmHistoricalSurfaceRadius,
        AsmHistoricalTopology,
    };

    let relation = |owner_ref, member_refs| AsmHistoricalRelation {
        owner_ref,
        member_refs,
    };
    let sphere_before = AsmHistoricalTopology {
        bodies: vec![7].into(),
        regions: vec![8].into(),
        shells: vec![9].into(),
        faces: vec![10].into(),
        surfaces: vec![20].into(),
        body_regions: vec![relation(7, vec![8])].into(),
        region_shells: vec![relation(8, vec![9])].into(),
        shell_faces: vec![relation(9, vec![10])].into(),
        face_loops: vec![relation(10, Vec::new())].into(),
        face_surfaces: vec![AsmHistoricalCarrierBinding {
            entity: 10,
            carrier: 20,
        }]
        .into(),
        surface_radii: vec![AsmHistoricalSurfaceRadius {
            surface: 20,
            radius: 5.0,
        }]
        .into(),
        ..Default::default()
    };
    let scope = scope_between(1, 0);
    let history = crate::test_support::history::history(
        "f3d:asm-history#1".into(),
        0,
        None,
        false,
        vec![
            state(1, 1, Some(0), AsmHistoricalTopology::default()),
            state(0, 0, None, sphere_before),
        ],
    );
    assert_eq!(
        super::super::feature_outputs::combine_deletes_solid(
            &scope,
            &[history],
            &ScopeHistories::default()
        ),
        Some(true)
    );
}

#[test]
fn combine_deletes_solid_rejects_three_use_edge_and_missing_coedge() {
    use cadmpeg_f3d_native::history_records::{
        AsmHistoricalCoedge, AsmHistoricalRelation, AsmHistoricalTopology,
    };

    let relation = |owner_ref, member_refs| AsmHistoricalRelation {
        owner_ref,
        member_refs,
    };
    let three_use = AsmHistoricalTopology {
        bodies: vec![7].into(),
        regions: vec![8].into(),
        shells: vec![9].into(),
        faces: vec![10].into(),
        loops: vec![11].into(),
        coedges: vec![12, 13, 15].into(),
        edges: vec![14].into(),
        body_regions: vec![relation(7, vec![8])].into(),
        region_shells: vec![relation(8, vec![9])].into(),
        shell_faces: vec![relation(9, vec![10])].into(),
        face_loops: vec![relation(10, vec![11])].into(),
        loop_coedges: vec![relation(11, vec![12, 13, 15])].into(),
        coedge_topology: vec![
            AsmHistoricalCoedge {
                coedge: 12,
                owner_loop: 11,
                edge: 14,
                next: 13,
                previous: 15,
                radial_next: 13,
            },
            AsmHistoricalCoedge {
                coedge: 13,
                owner_loop: 11,
                edge: 14,
                next: 15,
                previous: 12,
                radial_next: 15,
            },
            AsmHistoricalCoedge {
                coedge: 15,
                owner_loop: 11,
                edge: 14,
                next: 12,
                previous: 13,
                radial_next: 12,
            },
        ]
        .into(),
        ..Default::default()
    };
    let scope = scope_between(1, 0);
    let check = |before: AsmHistoricalTopology| {
        let history = crate::test_support::history::history(
            "f3d:asm-history#1".into(),
            0,
            None,
            false,
            vec![
                state(1, 1, Some(0), AsmHistoricalTopology::default()),
                state(0, 0, None, before),
            ],
        );
        super::super::feature_outputs::combine_deletes_solid(
            &scope,
            &[history],
            &ScopeHistories::default(),
        )
    };
    assert_eq!(check(three_use.clone()), Some(false));

    let mut touching = three_use.clone();
    touching.coedges = vec![12, 13, 15, 16].into();
    touching.loop_coedges = vec![relation(11, vec![12, 13, 15, 16])].into();
    let mut fourth = touching.coedge_topology[2].clone();
    fourth.coedge = 16;
    touching.coedge_topology.push(fourth);
    assert_eq!(check(touching), Some(true));

    let mut missing_coedge = three_use;
    missing_coedge.coedge_topology.pop();
    assert_eq!(check(missing_coedge), None);
}
