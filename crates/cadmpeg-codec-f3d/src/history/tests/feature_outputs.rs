// SPDX-License-Identifier: Apache-2.0

use crate::test_support::history::bodies_topology;
use cadmpeg_core::serde_erase::json;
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
    topology: crate::history_records::AsmHistoricalTopology,
) -> crate::test_support::history::State {
    (
        crate::history_records::AsmDeltaState {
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
) -> crate::records::feature::scope::DesignParameterScope {
    use crate::records::feature::scope::{DesignFeatureKind, DesignParameterScope};
    let mut scope = DesignParameterScope::empty(
        &format!("f3d:Design/BulkStream.dat:design-parameter-scope#{state_id}"),
        DesignFeatureKind::BaseFeature,
        1,
    );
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
    crate::records::feature::scope::DesignParameterScope,
    crate::history_records::AsmHistory,
    cadmpeg_ir::topology::Body,
) {
    use crate::history_records::AsmHistoricalTopology;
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
            draft.payload = crate::records::feature::scope::DesignFeatureKind::Split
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
    let resolves = |history: &crate::history_records::AsmHistory, current, previous| {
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

#[test]
fn feature_output_binding_preserves_base_feature_selection() {
    let (mut feature, scope, history, body) = output_binding_inputs();
    crate::test_support::producers::bind_feature_outputs(
        std::slice::from_mut(&mut feature),
        &[scope],
        &mut [history],
        std::slice::from_ref(&body),
        &Default::default(),
        None,
    )
    .unwrap();
    assert_eq!(feature.outputs.len(), 1);
    assert_eq!(feature.outputs[0], body.id);
}

fn native_base_feature() -> (
    FeatureRow,
    crate::records::feature::scope::DesignParameterScope,
    crate::history_records::AsmHistory,
    cadmpeg_ir::topology::Body,
) {
    let (mut feature, scope, history, body) = output_binding_inputs();
    feature.outputs.clear();
    (feature, scope, history, body)
}

#[test]
fn stored_body_scope_uses_unique_complete_history_outputs() {
    let (mut feature, scope, history, body) = native_base_feature();
    let bound = crate::test_support::producers::bind_feature_outputs(
        std::slice::from_mut(&mut feature),
        std::slice::from_ref(&scope),
        &mut [history],
        std::slice::from_ref(&body),
        &Default::default(),
        None,
    )
    .unwrap();
    assert_eq!(bound.bodies[&scope.id], [body.id.clone()]);
}

#[test]
fn stored_body_scope_reports_recipe_absence_from_snapshot_kind() {
    use crate::records::feature::scope::DesignScopePayloadMut;
    let (mut feature, mut scope, history, body) = native_base_feature();
    crate::test_support::producers::bind_feature_outputs(
        std::slice::from_mut(&mut feature),
        std::slice::from_ref(&scope),
        &mut [history],
        &[body],
        &Default::default(),
        None,
    )
    .unwrap();
    if let DesignScopePayloadMut::BaseFeature(slot) = scope.payload_mut() {
        *slot = Some(
            json::from_value(cadmpeg_core::json!({
                "body_entity_suffixes":[81], "body_entity_suffix_offsets":[22],
                "body_reference_records":[81], "body_reference_record_offsets":[22],
                "parameter_body_record":91, "parameter_body_record_offset":100,
                "auxiliary_record":92, "auxiliary_record_offset":120,
                "envelope_guid":"aaaaaaaa-bbbb-4ccc-8ddd-eeeeeeeeeeee",
                "envelope_guid_offset":140, "tag_body_based_on_faces":true,
                "tag_body_based_on_faces_offset":90
            }))
            .unwrap(),
        );
    } else {
        panic!("Base Feature payload");
    }
}

fn history_in_source(source: &str, bodies: &[i64]) -> crate::history_records::AsmHistory {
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
    assert_eq!(bound.bodies[&scope.id], [active.id]);
    let unbound =
        [2, 3].map(|slot| BodyId::mint(format!("f3d:brep/first.smbh/brep:entity#{slot}")).unwrap());
    assert_eq!(bound.unbound[&scope.id], unbound);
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

#[test]
fn stored_body_scope_binds_explicit_body_members_without_history() {
    let (mut feature, scope, _, body) = output_binding_inputs();
    feature.made = Made::Stored(vec![body.id.clone()]);
    feature.outputs.clear();
    crate::test_support::producers::bind_feature_outputs(
        std::slice::from_mut(&mut feature),
        &[scope],
        &mut [],
        std::slice::from_ref(&body),
        &Default::default(),
        None,
    )
    .unwrap();
    assert_eq!(feature.outputs, [body.id]);
}

fn solid_box_topology(
    body: i64,
    min_pt: cadmpeg_ir::math::Point3,
    max_pt: cadmpeg_ir::math::Point3,
) -> crate::history_records::AsmHistoricalTopology {
    use crate::history_records::{
        AsmHistoricalCarrierBinding, AsmHistoricalCoedge, AsmHistoricalEdge, AsmHistoricalPoint,
        AsmHistoricalRelation, AsmHistoricalTopology,
    };
    AsmHistoricalTopology {
        bodies: vec![body],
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
    use crate::history_records::{
        AsmHistoricalCoedge, AsmHistoricalRelation, AsmHistoricalTopology,
    };
    use cadmpeg_ir::math::Point3;

    // 1-face closed solid (e.g. sphere or torus with 1 face, shell closed, coedges on edge >= 2)
    let closed_solid =
        solid_box_topology(1, Point3::new(0.0, 0.0, 0.0), Point3::new(1.0, 1.0, 1.0));
    assert!(super::super::historical_index::HistoricalBodyIndex::new(&closed_solid).is_solid(1));

    // 2-face open sheet (edge 8 only has 1 coedge incidence, coedge 7)
    let open_sheet = AsmHistoricalTopology {
        bodies: vec![1],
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
    assert!(!super::super::historical_index::HistoricalBodyIndex::new(&open_sheet).is_solid(1));
}

#[test]
fn changed_topology_family_refs_includes_carriers() {
    use crate::history_records::AsmHistoricalTopologyDelta;
    let mut delta = AsmHistoricalTopologyDelta::default();
    delta.points.inserted = vec![101];
    delta.surfaces.updated = vec![102];
    delta.curves.deleted = vec![103];
    delta.pcurves.inserted = vec![104];

    let changed = super::super::body_closures::changed_topology_family_refs(&delta, false);
    assert!(changed.contains(&101));
    assert!(changed.contains(&102));
    assert!(!changed.contains(&103)); // deleted = false

    let deleted = super::super::body_closures::changed_topology_family_refs(&delta, true);
    assert!(deleted.contains(&103));
}

#[test]
fn feature_outputs_include_bodies_changed_before_the_terminal_scope_state() {
    use crate::history_records::AsmHistoricalTopology;
    let (mut feature, _, _, body) = native_base_feature();
    let scope = scope_between(2, 0);
    feature.native_ref = Some(scope.id.clone());
    let mut histories = [crate::test_support::history::history(
        "f3d:asm-history#1".into(),
        0,
        None,
        false,
        vec![
            state(2, 2, Some(1), bodies_topology(&[1])),
            state(1, 1, Some(0), bodies_topology(&[1])),
            state(0, 0, None, AsmHistoricalTopology::default()),
        ],
    )];
    let losses = crate::test_support::producers::bind_feature_outputs(
        std::slice::from_mut(&mut feature),
        &[scope],
        &mut histories,
        std::slice::from_ref(&body),
        &Default::default(),
        None,
    )
    .unwrap()
    .losses;
    assert_eq!(feature.outputs.as_slice(), [body.id]);
    assert!(!losses.iter().any(|loss| {
        loss.code == crate::loss::F3dLossCode::FeatureOutputStateChainUnbound.kind()
    }));
}

#[test]
fn feature_output_interval_refusal_has_a_loss() {
    for refusal in ["truncated", "ambiguous", "link mutation"] {
        let (mut feature, scope, mut history, body) = native_base_feature();
        let mut histories = match refusal {
            "truncated" => {
                history.states_mut().truncate(1);
                vec![history]
            }
            "ambiguous" => vec![history.clone(), history],
            _ => {
                history.states_mut()[0].next_ref = Some(1);
                vec![history]
            }
        };
        let losses = crate::test_support::producers::bind_feature_outputs(
            std::slice::from_mut(&mut feature),
            &[scope],
            &mut histories,
            &[body],
            &Default::default(),
            None,
        )
        .unwrap()
        .losses;
        assert!(feature.outputs.is_empty());
        assert!(losses.iter().any(|loss| {
            loss.code == crate::loss::F3dLossCode::FeatureOutputStateChainUnbound.kind()
        }));
    }
}

#[test]
fn feature_outputs_follow_bound_history_when_numeric_states_repeat() {
    use std::collections::HashMap;
    let mut first = active_body();
    first.id = cadmpeg_ir::ids::BodyId::mint("f3d:brep/first.smbh/brep:entity#1").unwrap();
    let mut second = active_body();
    second.id = cadmpeg_ir::ids::BodyId::mint("f3d:brep/second.smbh/brep:entity#1").unwrap();
    for (source, expected) in [("first.smbh", &first), ("second.smbh", &second)] {
        for reversed in [false, true] {
            let (mut feature, scope, _, _) = native_base_feature();
            let selected = history_in_source(source, &[1]).id;
            let bindings = HashMap::from([(scope.id.clone(), selected)]);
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

#[test]
fn stored_body_scope_keeps_equal_state_without_a_stored_body_proof_unbound() {
    let (mut feature, _, _, _) = native_base_feature();
    let scope = scope_between(0, 0);
    feature.native_ref = Some(scope.id.clone());
    let history = crate::test_support::history::history(
        "f3d:asm-history#1".into(),
        0,
        None,
        false,
        vec![state(0, 0, None, bodies_topology(&[]))],
    );
    crate::test_support::producers::bind_feature_outputs(
        std::slice::from_mut(&mut feature),
        &[scope],
        &mut [history],
        &[],
        &Default::default(),
        None,
    )
    .unwrap();
    assert!(feature.outputs.is_empty());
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
