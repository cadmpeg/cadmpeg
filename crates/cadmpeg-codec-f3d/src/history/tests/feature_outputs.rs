// SPDX-License-Identifier: Apache-2.0

use cadmpeg_core::serde_erase::json;

fn active_body() -> cadmpeg_ir::topology::Body {
    let mut body = cadmpeg_ir::examples::unit_cube()
        .unwrap()
        .geometry
        .bodies
        .remove(0);
    body.id = cadmpeg_ir::ids::BodyId::mint("f3d:brep:entity#1").unwrap();
    body
}

pub(super) fn base_feature() -> cadmpeg_ir::features::Feature {
    use cadmpeg_ir::features::evaluation::FeatureEvaluation;
    use cadmpeg_ir::features::selections::BodySelection;
    use cadmpeg_ir::features::{Feature, FeatureDefinition, FeatureId, FeatureOperation};
    use cadmpeg_ir::ids::BodyId;
    Feature {
        product_definition: None,
        id: FeatureId::mint("test:model:feature#feature").unwrap(),
        ordinal: 0,
        name: None,
        suppressed: None,
        dependencies: Default::default(),
        source_properties: Default::default(),
        source_tag: Some("Base Feature".into()),
        source_text: None,
        source_content: Default::default(),
        evaluation: FeatureEvaluation::new(
            FeatureDefinition::Operation(FeatureOperation::BaseFeature {
                bodies: BodySelection::Native("native:scope".into()),
            }),
            cadmpeg_ir::features::selections::DistinctMembers::try_from(vec![
                BodyId::mint("test:model:body#2").unwrap(),
                BodyId::mint("test:model:body#1").unwrap(),
            ])
            .unwrap(),
        ),
        native_ref: Some("native:scope".into()),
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
            id: format!("f3d:asm-delta-state#{state_id}"),
            parent: "f3d:asm-history#1".into(),
            byte_offset: 0,
            state_id,
            version_flag: 1,
            state_flag: 0,
            previous_ref: None,
            next_ref,
            node_index,
            partner_ref: None,
            owner_ref: 0,
            bulletin_boards: Vec::new(),
            records: Vec::new(),
            transition: None,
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

fn bodies_topology(bodies: &[i64]) -> crate::history_records::AsmHistoricalTopology {
    use crate::history_records::{AsmHistoricalRelation, AsmHistoricalTopology};
    AsmHistoricalTopology {
        bodies: bodies.to_vec(),
        body_regions: bodies
            .iter()
            .map(|&owner_ref| AsmHistoricalRelation {
                owner_ref,
                member_refs: Vec::new(),
            })
            .collect(),
        ..AsmHistoricalTopology::default()
    }
}

fn output_binding_inputs() -> (
    cadmpeg_ir::features::Feature,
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
    use cadmpeg_ir::features::direct_edit::SplitBodyTool;
    use cadmpeg_ir::features::selections::{BodySelection, FaceSelection};
    use cadmpeg_ir::features::{FeatureDefinition, FeatureOperation};
    let mut feature = base_feature();
    feature
        .evaluation
        .set_definition(FeatureDefinition::Operation(FeatureOperation::SplitBody {
            extend_tool: None,
            targets: BodySelection::Unresolved,
            tool: SplitBodyTool::Faces(FaceSelection::Unresolved),
        }));
    feature.evaluation.set_outputs(Default::default());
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
    assert_eq!(complete.evaluation.outputs(), &[body.id.clone()]);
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
    assert!(feature.evaluation.outputs().is_empty());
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
    assert!(feature.evaluation.outputs().is_empty());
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
            _ => unreachable!(),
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
    assert_eq!(feature.evaluation.outputs().len(), 1);
    assert_eq!(feature.evaluation.outputs()[0], body.id);
}

fn native_base_feature() -> (
    cadmpeg_ir::features::Feature,
    crate::records::feature::scope::DesignParameterScope,
    crate::history_records::AsmHistory,
    cadmpeg_ir::topology::Body,
) {
    let (mut feature, scope, history, body) = output_binding_inputs();
    feature
        .evaluation
        .set_definition(cadmpeg_ir::features::FeatureDefinition::Operation(
            cadmpeg_ir::features::FeatureOperation::Native {
                kind: "Base Feature".into(),
                parameters: Default::default(),
            },
        ));
    feature.evaluation.set_outputs(Default::default());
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
            assert_eq!(feature.evaluation.outputs(), &[expected.id.clone()]);
        }
    }
}

#[test]
fn stored_body_scope_binds_explicit_body_members_without_history() {
    use cadmpeg_ir::features::selections::BodySelection;
    use cadmpeg_ir::features::{FeatureDefinition, FeatureOperation};
    let (mut feature, scope, _, body) = output_binding_inputs();
    feature
        .evaluation
        .set_definition(FeatureDefinition::Operation(
            FeatureOperation::BaseFeature {
                bodies: BodySelection::Resolved {
                    bodies: cadmpeg_ir::features::selections::DistinctMembers::try_from(vec![body
                        .id
                        .clone()])
                    .unwrap(),
                    native: scope.id.clone(),
                },
            },
        ));
    feature.evaluation.set_outputs(Default::default());
    crate::test_support::producers::bind_feature_outputs(
        std::slice::from_mut(&mut feature),
        &[scope],
        &mut [],
        std::slice::from_ref(&body),
        &Default::default(),
        None,
    )
    .unwrap();
    assert_eq!(feature.evaluation.outputs(), &[body.id]);
}

const DERIVED_KINDS: [&str; 2] = ["Derived Base Feature", "DerivedBaseFeature"];

fn derived_scope(
    kind: &str,
    state_id: i64,
    previous_state_id: i64,
) -> crate::records::feature::scope::DesignParameterScope {
    use crate::records::feature::scope::{DesignFeatureKind, DesignParameterScope};
    let mut scope = DesignParameterScope::empty(
        &format!("f3d:Design/BulkStream.dat:design-parameter-scope#{state_id}"),
        DesignFeatureKind::try_from(kind.to_owned()).unwrap(),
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

fn derived_native_feature(
    scope: &crate::records::feature::scope::DesignParameterScope,
) -> cadmpeg_ir::features::Feature {
    let (mut feature, _, _, _) = native_base_feature();
    feature.native_ref = Some(scope.id.clone());
    feature
        .evaluation
        .set_definition(cadmpeg_ir::features::FeatureDefinition::Operation(
            cadmpeg_ir::features::FeatureOperation::Native {
                kind: scope.kind_name().into(),
                parameters: Default::default(),
            },
        ));
    feature
}

#[test]
fn derived_base_scope_without_proven_bodies_stays_native() {
    use cadmpeg_ir::features::{FeatureDefinition, FeatureOperation};
    for kind in DERIVED_KINDS {
        for refusal in [
            "missing body",
            "duplicate state",
            "ambiguous body",
            "no history",
        ] {
            let scope = derived_scope(kind, 1, 0);
            let mut feature = derived_native_feature(&scope);
            let (_, _, history, body) = native_base_feature();
            let mut histories = vec![history];
            let bodies = match refusal {
                "duplicate state" => {
                    histories.push(native_base_feature().2);
                    vec![body]
                }
                "ambiguous body" => {
                    let mut other = body.clone();
                    other.id = cadmpeg_ir::ids::BodyId::mint("test:model:body#1").unwrap();
                    vec![body, other]
                }
                "no history" => {
                    histories.clear();
                    vec![body]
                }
                _ => Vec::new(),
            };
            crate::test_support::producers::bind_feature_outputs(
                std::slice::from_mut(&mut feature),
                std::slice::from_ref(&scope),
                &mut histories,
                &bodies,
                &Default::default(),
                None,
            )
            .unwrap();
            assert!(
                matches!(
                    feature.evaluation.definition(),
                    FeatureDefinition::Operation(FeatureOperation::Native { kind: native, .. })
                        if native.as_str() == kind
                ),
                "{kind} {refusal}"
            );
        }
    }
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
        }],
        region_shells: vec![AsmHistoricalRelation {
            owner_ref: 2,
            member_refs: vec![3],
        }],
        shell_faces: vec![AsmHistoricalRelation {
            owner_ref: 3,
            member_refs: vec![4],
        }],
        face_loops: vec![AsmHistoricalRelation {
            owner_ref: 4,
            member_refs: vec![5],
        }],
        loop_coedges: vec![AsmHistoricalRelation {
            owner_ref: 5,
            member_refs: vec![6, 7],
        }],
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
        ],
        edge_vertices: vec![AsmHistoricalEdge {
            edge: 8,
            start_vertex: 10,
            end_vertex: 11,
        }],
        vertex_points: vec![
            AsmHistoricalCarrierBinding {
                entity: 10,
                carrier: 20,
            },
            AsmHistoricalCarrierBinding {
                entity: 11,
                carrier: 21,
            },
        ],
        point_positions: vec![
            AsmHistoricalPoint {
                point: 20,
                position: min_pt,
            },
            AsmHistoricalPoint {
                point: 21,
                position: max_pt,
            },
        ],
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
        }],
        region_shells: vec![AsmHistoricalRelation {
            owner_ref: 2,
            member_refs: vec![3],
        }],
        shell_faces: vec![AsmHistoricalRelation {
            owner_ref: 3,
            member_refs: vec![4, 5],
        }],
        face_loops: vec![AsmHistoricalRelation {
            owner_ref: 4,
            member_refs: vec![6],
        }],
        loop_coedges: vec![AsmHistoricalRelation {
            owner_ref: 6,
            member_refs: vec![7],
        }],
        coedge_topology: vec![AsmHistoricalCoedge {
            coedge: 7,
            owner_loop: 6,
            edge: 8,
            next: 7,
            previous: 7,
            radial_next: 7,
        }],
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
fn stored_false_shell_retained_on_bbox_growth() {
    use cadmpeg_ir::features::evaluation::FeatureEvaluation;
    use cadmpeg_ir::features::selections::{DistinctMembers, FaceSelection};
    use cadmpeg_ir::features::{Feature, FeatureDefinition, FeatureId, FeatureOperation};
    use cadmpeg_ir::math::Point3;

    let scope = scope_between(1, 0);
    let mut feature = Feature {
        id: FeatureId::mint("test:model:feature#shell").unwrap(),
        ordinal: 0,
        name: None,
        suppressed: None,
        dependencies: Default::default(),
        source_properties: Default::default(),
        source_tag: Some("Shell".into()),
        source_text: None,
        source_content: Default::default(),
        evaluation: FeatureEvaluation::new(
            FeatureDefinition::Operation(FeatureOperation::Shell {
                bodies: None,
                removed_faces: FaceSelection::Faces(vec![]),
                thickness: None,
                outward: Some(false),
                mode: None,
                join: None,
                resolve_intersections: None,
                allow_self_intersections: None,
            }),
            DistinctMembers::try_from(vec![]).unwrap(),
        ),
        native_ref: Some(scope.id.clone()),
        product_definition: None,
    };

    // State 0 bbox width = 10.0; State 1 bbox width = 20.0 (grew > 1.0e-3)
    let history = crate::test_support::history::history(
        "f3d:asm-history#1".into(),
        0,
        None,
        false,
        vec![
            state(
                1,
                1,
                Some(0),
                solid_box_topology(1, Point3::new(0.0, 0.0, 0.0), Point3::new(20.0, 10.0, 10.0)),
            ),
            state(
                0,
                0,
                None,
                solid_box_topology(1, Point3::new(0.0, 0.0, 0.0), Point3::new(10.0, 10.0, 10.0)),
            ),
        ],
    );

    crate::test_support::producers::bind_feature_outputs(
        std::slice::from_mut(&mut feature),
        std::slice::from_ref(&scope),
        &mut [history],
        &[],
        &Default::default(),
        None,
    )
    .unwrap();

    let FeatureDefinition::Operation(FeatureOperation::Shell { outward, .. }) =
        feature.evaluation.definition()
    else {
        panic!("expected Shell");
    };
    // Must remain Some(false), NOT overwritten with Some(true)
    assert_eq!(*outward, Some(false));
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
    assert_eq!(feature.evaluation.outputs().as_slice(), [body.id]);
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
        assert!(feature.evaluation.outputs().is_empty());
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
            feature
                .evaluation
                .set_definition(cadmpeg_ir::features::FeatureDefinition::Operation(
                    cadmpeg_ir::features::FeatureOperation::MoveFace {
                        faces: cadmpeg_ir::features::selections::FaceSelection::Unresolved,
                        motion: cadmpeg_ir::features::direct_edit::FaceMotion::Offset {
                            distance: cadmpeg_ir::scalar::Length::new(5.0).unwrap(),
                        },
                    },
                ));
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
            assert_eq!(feature.evaluation.outputs(), &[expected.id.clone()]);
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
    assert!(feature.evaluation.outputs().is_empty());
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
    assert!(feature.evaluation.outputs().is_empty());
}

mod stored_results;
mod unbound_states;

#[test]
fn base_feature_output_blob_selects_its_complete_output_chain() {
    let (mut feature, scope, mut history, mut body) = output_binding_inputs();
    body.id = cadmpeg_ir::ids::BodyId::mint("f3d:brep/selected.smbh/brep:entity#1").unwrap();
    feature
        .evaluation
        .set_definition(cadmpeg_ir::features::FeatureDefinition::Operation(
            cadmpeg_ir::features::FeatureOperation::BaseFeature {
                bodies: cadmpeg_ir::features::selections::BodySelection::Resolved {
                    bodies: cadmpeg_ir::features::selections::DistinctMembers::try_from(vec![body
                        .id
                        .clone()])
                    .unwrap(),
                    native: scope.id.clone(),
                },
            },
        ));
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
    assert_eq!(feature.evaluation.outputs(), &[body.id]);
}
